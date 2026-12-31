use super::*;
use crate::preview::{Source, Thread, ThreadPreviews, Update};
use crate::preview_stream::{
    Feed, Input, InputHandle, KeyAction, MouseAction, PreviewControl, View,
};
use gpui::{
    KeyUpEvent, Keystroke, MouseDownEvent, MouseMoveEvent, MouseUpEvent, RenderImage, ScrollEvent,
    Task,
};
use gpui_component::Disableable as _;
use right_panel::Active;
use std::sync::Arc;

use super::preview_input;

mod desktop;
pub(super) use desktop::owns;
#[cfg(all(target_os = "macos", not(test)))]
mod webkit;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct BrowserTarget {
    thread: Thread,
    tab: String,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct DeviceTarget {
    thread: Thread,
    host_id: String,
    device_id: String,
    platform: String,
}

struct BrowserView {
    state: tokio::sync::watch::Receiver<View>,
    feed: InputHandle,
    interactive: bool,
    input: preview_input::State,
    sampled: View,
    _observe: Task<()>,
}

impl BrowserView {
    fn control(&self) -> Option<PreviewControl> {
        self.feed.control()
    }

    fn frame_size(&self) -> Option<(u32, u32)> {
        let View::Frame(frame) = &self.sampled else {
            return None;
        };
        let size = frame.size(0);
        (size.width.0 > 0 && size.height.0 > 0)
            .then_some((size.width.0 as u32, size.height.0 as u32))
    }
}

impl Drop for BrowserView {
    fn drop(&mut self) {
        self.feed.deactivate();
    }
}

#[derive(Default)]
pub(super) struct BrowserViews {
    #[cfg(test)]
    pub(super) managed_primary: bool,
    visible: HashMap<BrowserTarget, BrowserView>,
    desktop: HashMap<BrowserTarget, desktop::DesktopView>,
    painted: Vec<Arc<RenderImage>>,
}

#[derive(Default)]
pub(super) struct DeviceViews {
    visible: HashMap<DeviceTarget, BrowserView>,
    painted: Vec<Arc<RenderImage>>,
}

impl BrowserView {
    fn state(&self) -> View {
        if self.state.has_changed().is_err() {
            // A terminal status survives sender drop, while a lost RPC session invalidates frames.
            return match &*self.state.borrow() {
                View::Ended(message) => View::Ended(message),
                _ => View::Ended("Browser preview disconnected."),
            };
        }
        self.state.borrow().clone()
    }
}

impl MainView {
    pub(super) fn preview_thread(&self) -> Option<Thread> {
        if self.pull_requests_open || self.issues_open {
            return None;
        }
        if let Some(linked) = &self.linked_thread {
            let connected = self
                .environments
                .iter()
                .any(|entry| entry.id == linked.environment && entry.connected);
            return connected.then(|| Thread {
                environment: linked.environment.clone(),
                id: linked.thread_id.clone(),
            });
        }
        let Status::Connected {
            environment_id,
            shell: Some(_),
            ..
        } = &self.status
        else {
            return None;
        };
        Some(Thread {
            environment: environment_id.clone(),
            id: self.selected_thread.clone()?,
        })
    }

    pub(super) fn current_previews(&self) -> Option<&ThreadPreviews> {
        self.previews.thread(&self.preview_thread()?)
    }

    pub(super) fn show_linked_server_preview(
        &mut self,
        event: &crate::details_card::ServerPreviewOpened,
        cx: &mut Context<Self>,
    ) {
        if self.preview_thread().as_ref() != Some(&event.owner)
            || !self
                .linked_details_props(0.)
                .is_some_and(|props| props.can_open_servers)
        {
            return;
        }
        let Some(source) = self
            .previews
            .open_server_reply(&event.owner, event.snapshot.clone())
        else {
            return;
        };
        self.right_panel_open.insert(event.owner.clone());
        self.right_panel_active
            .insert(event.owner.clone(), Active::Preview(source));
        cx.notify();
    }

    pub(super) fn update_previews(
        &mut self,
        environment: &str,
        update: Update,
        cx: &mut Context<Self>,
    ) {
        if matches!(&update, Update::BrowserReset) {
            self.browser_views
                .desktop
                .retain(|target, _| target.thread.environment != environment);
            self.browser_views
                .visible
                .retain(|target, _| target.thread.environment != environment);
        }
        let auto_show = self.settings.read(cx).browser_auto_show(cx);
        let opener = update.closed_browser().and_then(|(id, source)| {
            let thread = Thread {
                environment: environment.to_owned(),
                id: id.to_owned(),
            };
            let opener = self.previews.thread(&thread)?.opener(&source)?;
            Some((thread, source, opener))
        });
        let open = &self.right_panel_open;
        let reveal = self.previews.apply(
            environment,
            update,
            auto_show,
            self.preview_sheet,
            |thread| open.contains(thread),
        );
        for (thread, source) in reveal {
            if let Some(previews) = self.previews.thread_mut(&thread) {
                previews.dock(&source);
            }
            self.right_panel_open.insert(thread.clone());
            self.right_panel_active
                .insert(thread, Active::Preview(source));
        }
        let current = self.preview_thread();
        let diff_available = self.panel_diff_available();
        self.right_panel_active.retain(|thread, active| {
            if thread.environment != environment {
                return true;
            }
            let Active::Preview(source) = active else {
                return true;
            };
            if let Some(previews) = self.previews.thread(thread) {
                if previews.metadata(source).is_some() {
                    return true;
                }
                let replacement = opener
                    .as_ref()
                    .filter(|(owner, closed, opener)| {
                        owner == thread && closed == &*source && previews.metadata(opener).is_some()
                    })
                    .map(|(_, _, opener)| opener)
                    .or_else(|| previews.tabs().next().map(|(source, _)| source));
                if let Some(replacement) = replacement {
                    *active = Active::Preview(replacement.clone());
                    return true;
                }
            }
            if self.primary_environment_id.as_deref() != Some(thread.environment.as_str())
                || (current.as_ref() == Some(thread) && !diff_available)
            {
                self.right_panel_open.remove(thread);
            }
            false
        });
        self.browser_views.visible.retain(|target, _| {
            self.previews
                .thread(&target.thread)
                .is_some_and(|previews| {
                    previews
                        .metadata(&Source::Browser(target.tab.clone()))
                        .is_some()
                })
        });
        cx.notify();
    }

    pub(super) fn float_preview_on_panel_close(
        &mut self,
        thread: &Thread,
        active: Option<Active>,
        cx: &App,
    ) {
        if self.settings.read(cx).browser_auto_show(cx)
            && let Some(Active::Preview(source)) = active
            && let Some(previews) = self.previews.thread_mut(thread)
        {
            previews.float_on_close(&source);
        }
    }

    fn browser_target(&self, thread: &Thread, source: &Source) -> Option<BrowserTarget> {
        let Source::Browser(tab) = source else {
            return None;
        };
        self.previews.thread(thread)?.metadata(source)?;
        Some(BrowserTarget {
            thread: thread.clone(),
            tab: tab.clone(),
        })
    }

    pub(super) fn browser_can_operate(&self, environment: &str) -> bool {
        self.session_permissions
            .get(environment)
            .is_some_and(|state| state.grants_named("preview:operate"))
    }

    /// Permission changes take effect immediately for already-mounted previews; the stream itself
    /// reconnects with the new `interactive` value on the next render.
    pub(super) fn sync_preview_input_gates(&mut self) {
        self.sync_desktop_pages(None);
        // The Android video socket also admits input. Drop it on a scope change, then
        // let the next render choose the read-only feed or a fresh socket.
        self.device_views.visible.retain(|target, view| {
            view.interactive
                == (target.platform == "android"
                    && self
                        .session_permissions
                        .get(&target.thread.environment)
                        .is_some_and(|state| state.grants_named("orchestration:operate")))
        });
        let permissions: HashMap<String, bool> = self
            .browser_views
            .visible
            .keys()
            .map(|target| {
                (
                    target.thread.environment.clone(),
                    self.browser_can_operate(&target.thread.environment),
                )
            })
            .collect();
        for (target, view) in &mut self.browser_views.visible {
            view.feed.set_permission(
                permissions
                    .get(&target.thread.environment)
                    .copied()
                    .unwrap_or(false),
            );
        }
    }

    fn device_target(&self, thread: &Thread, source: &Source) -> Option<DeviceTarget> {
        let Source::Device { host_id, device_id } = source else {
            return None;
        };
        let platform = self
            .previews
            .thread(thread)
            .and_then(|previews| previews.device_platform(source))?;
        Some(DeviceTarget {
            thread: thread.clone(),
            host_id: host_id.clone(),
            device_id: device_id.clone(),
            platform: platform.to_owned(),
        })
    }

    pub(super) fn sync_browser_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut wanted_browser = HashSet::new();
        let mut wanted_desktop = HashSet::new();
        let mut wanted_devices = HashSet::new();
        if let Some(thread) = self.preview_thread() {
            let floating = self
                .previews
                .thread(&thread)
                .and_then(ThreadPreviews::floating);
            let docked = self
                .right_panel_is_open()
                .then(|| self.active_surface())
                .flatten();
            let docked = match docked.as_ref() {
                Some(Active::Preview(source)) => Some(source),
                _ => None,
            };
            for source in floating.into_iter().chain(docked) {
                match source {
                    Source::Browser(_) => {
                        let Some(target) = self.browser_target(&thread, source) else {
                            continue;
                        };
                        let runtime = self
                            .previews
                            .thread(&thread)
                            .and_then(|previews| previews.browser_runtime(source));
                        if runtime == Some("server") {
                            wanted_browser.insert(target);
                        } else {
                            wanted_desktop.insert(target);
                        }
                    }
                    Source::Device { host_id, device_id } => {
                        let Some(platform) = self
                            .previews
                            .thread(&thread)
                            .and_then(|previews| previews.device_platform(source))
                        else {
                            continue;
                        };
                        wanted_devices.insert(DeviceTarget {
                            thread: thread.clone(),
                            host_id: host_id.clone(),
                            device_id: device_id.clone(),
                            platform: platform.to_owned(),
                        });
                    }
                }
            }
        }
        self.sync_desktop_pages(Some(&wanted_desktop));
        for (target, view) in &self.browser_views.desktop {
            if view.tunneled() {
                wanted_browser.insert(target.clone());
            }
        }
        self.browser_views
            .visible
            .retain(|target, _| wanted_browser.contains(target));
        let permissions: HashMap<String, bool> = self
            .browser_views
            .visible
            .keys()
            .map(|target| {
                (
                    target.thread.environment.clone(),
                    self.browser_can_operate(&target.thread.environment),
                )
            })
            .collect();
        let mut reconnect = Vec::new();
        for (target, view) in &mut self.browser_views.visible {
            let interactive = permissions
                .get(&target.thread.environment)
                .copied()
                .unwrap_or(false);
            view.feed.set_permission(interactive);
            if view.interactive != interactive {
                reconnect.push(target.clone());
            }
        }
        for target in reconnect {
            self.browser_views.visible.remove(&target);
        }
        for target in wanted_browser {
            if self.browser_views.visible.contains_key(&target) {
                continue;
            }
            let sender = if self.linked_thread.is_none() {
                Some(self.actions.clone())
            } else {
                crate::environments::sender(&target.thread.environment)
            };
            let interactive = self.browser_can_operate(&target.thread.environment);
            let (feed, mut receiver) = Feed::channel();
            feed.set_active(true);
            feed.set_permission(interactive);
            feed.bind_tab(&target.tab);
            let state = receiver.clone();
            let input = feed.input_handle();
            let observe = cx.spawn(async move |this, cx| {
                loop {
                    let closed = receiver.changed().await.is_err();
                    if this.update(cx, |_, cx| cx.notify()).is_err() || closed {
                        break;
                    }
                }
            });
            let action = || {
                #[cfg(unix)]
                if let Some(view) = self
                    .browser_views
                    .desktop
                    .get(&target)
                    .filter(|view| view.tunneled())
                {
                    return view.tunnel_action(&target, feed.clone());
                }
                Action::ViewBrowserPreview {
                    environment_id: target.thread.environment.clone(),
                    thread_id: target.thread.id.clone(),
                    tab_id: target.tab.clone(),
                    interactive,
                    feed: feed.clone(),
                }
            };
            if !sender.is_some_and(|sender| sender.try_send(action()).is_ok()) {
                feed.publish(View::Ended("Browser preview disconnected."));
            }
            self.browser_views.visible.insert(
                target,
                BrowserView {
                    state,
                    feed: input,
                    interactive,
                    input: preview_input::State::new(cx.focus_handle()),
                    sampled: View::Connecting,
                    _observe: observe,
                },
            );
        }

        self.device_views
            .visible
            .retain(|target, _| wanted_devices.contains(target));
        for target in wanted_devices {
            if self.device_views.visible.contains_key(&target) {
                continue;
            }
            let sender = if self.linked_thread.is_none() {
                Some(self.actions.clone())
            } else {
                crate::environments::sender(&target.thread.environment)
            };
            let (feed, mut receiver) = Feed::channel();
            let interactive = target.platform == "android"
                && self
                    .session_permissions
                    .get(&target.thread.environment)
                    .is_some_and(|state| state.grants_named("orchestration:operate"));
            feed.set_permission(interactive);
            let state = receiver.clone();
            let input = feed.input_handle();
            let observe = cx.spawn(async move |this, cx| {
                loop {
                    let closed = receiver.changed().await.is_err();
                    if this.update(cx, |_, cx| cx.notify()).is_err() || closed {
                        break;
                    }
                }
            });
            if !sender.is_some_and(|sender| {
                sender
                    .try_send(Action::ViewDevicePreview {
                        environment_id: target.thread.environment.clone(),
                        host_id: target.host_id.clone(),
                        device_id: target.device_id.clone(),
                        platform: target.platform.clone(),
                        feed: feed.clone(),
                    })
                    .is_ok()
            }) {
                feed.publish(View::Ended("Device video disconnected."));
            }
            self.device_views.visible.insert(
                target,
                BrowserView {
                    state,
                    feed: input,
                    interactive,
                    input: preview_input::State::new(cx.focus_handle()),
                    sampled: View::Connecting,
                    _observe: observe,
                },
            );
        }

        let mut frames: Vec<_> = self
            .browser_views
            .visible
            .values_mut()
            .filter_map(|viewer| {
                viewer.sampled = viewer.state();
                match &viewer.sampled {
                    View::Frame(frame) => Some(frame.clone()),
                    _ => None,
                }
            })
            .collect();
        frames.extend(
            self.device_views
                .visible
                .values_mut()
                .filter_map(|viewer| {
                    viewer.sampled = viewer.state();
                    match &viewer.sampled {
                        View::Frame(frame) => Some(frame.clone()),
                        _ => None,
                    }
                })
                .collect::<Vec<_>>(),
        );
        let old_browser = std::mem::replace(&mut self.browser_views.painted, frames.clone());
        let old_device = std::mem::replace(&mut self.device_views.painted, frames);
        for old in old_browser.into_iter().chain(old_device) {
            if !self
                .browser_views
                .painted
                .iter()
                .any(|frame| Arc::ptr_eq(frame, &old))
            {
                let _ = window.drop_image(old);
            }
        }
    }

    pub(super) fn preview_info(
        &mut self,
        source: &Source,
        floating: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(thread) = self.preview_thread() else {
            return div();
        };
        let Some((label, status)) = self
            .previews
            .thread(&thread)
            .and_then(|previews| previews.metadata(source))
        else {
            return div();
        };
        let mut info = v_flex()
            .min_w_0()
            .gap_1()
            .child(div().truncate().text_sm().child(label.to_owned()))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(status),
            );
        let browser_target = self.browser_target(&thread, source);
        if let Some(target) = &browser_target
            && self
                .current_previews()
                .and_then(|tabs| tabs.browser_runtime(source))
                == Some("desktop")
        {
            match self.browser_views.visible.get(target).map(|v| &v.sampled) {
                None => return info.child(self.desktop_info(target.clone(), floating, cx)),
                Some(View::Ended(message)) => {
                    return info
                        .child(div().text_xs().child(*message))
                        .child(self.desktop_info(target.clone(), floating, cx));
                }
                Some(View::Connecting) => return info.child("Preparing private Chromium…"),
                _ => {}
            }
        }
        let browser_view = browser_target
            .as_ref()
            .and_then(|target| self.browser_views.visible.get(target));
        let device_view = self
            .device_target(&thread, source)
            .and_then(|target| self.device_views.visible.get(&target));
        if let Some(control) = browser_view.and_then(BrowserView::control) {
            let can_operate = self.browser_can_operate(&thread.environment) && control.can_operate;
            let label = match (can_operate, control.controller.as_str()) {
                (false, _) => "Read-only",
                (true, "you") => "You have control",
                (true, "agent") => "Agent has control",
                (true, "another-viewer") => "Another viewer has control",
                _ => "Watching",
            };
            let mut row = h_flex().gap_2().items_center().flex_wrap().child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            );
            if can_operate && let Some(target) = browser_target.clone() {
                let release = control.controller == "you";
                let enabled = release || control.controller != "another-viewer";
                let selector = if floating {
                    "floating-browser-control"
                } else {
                    "docked-browser-control"
                };
                row = row.child(
                    div().debug_selector(move || selector.to_owned()).child(
                        Button::new(format!("preview-control-{}", target.tab))
                            .outline()
                            .small()
                            .label(if release {
                                "Release control"
                            } else {
                                "Take control"
                            })
                            .disabled(!enabled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send_preview_control(&target, release, cx);
                            })),
                    ),
                );
            }
            info = info.child(row);
        }
        let view = match source {
            Source::Browser(_) => browser_view.map(|viewer| &viewer.sampled),
            Source::Device { .. } => device_view.map(|viewer| &viewer.sampled),
        };
        let message = match view {
            Some(View::Frame(frame)) => {
                let selector = match (source, floating) {
                    (Source::Browser(_), true) => "floating-browser-frame",
                    (Source::Browser(_), false) => "docked-browser-frame",
                    (Source::Device { .. }, true) => "floating-device-frame",
                    (Source::Device { .. }, false) => "docked-device-frame",
                };
                let image = gpui::img(frame.clone()).size_full();
                let mut surface = div()
                    .id(selector)
                    .debug_selector(move || selector.to_owned())
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .when(floating, |frame| frame.h(px(128.)))
                    .when(!floating, |frame| frame.flex_1());
                if let Some(target) = browser_target.clone()
                    && let Some(view) = self.browser_views.visible.get(&target)
                {
                    let focus = view.input.focus.clone();
                    let bounds = view.input.bounds.clone();
                    let measure = bounds.clone();
                    surface = surface
                        .track_focus(&focus)
                        .key_context("BrowserPreview")
                        .on_mouse_down(MouseButton::Left, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.preview_mouse_down(&target, event, window, cx)
                            })
                        })
                        .on_mouse_down(MouseButton::Right, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.preview_mouse_down(&target, event, window, cx)
                            })
                        })
                        .on_mouse_down(MouseButton::Middle, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                this.preview_mouse_down(&target, event, window, cx)
                            })
                        })
                        .on_mouse_up(MouseButton::Left, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                                this.preview_mouse_up(&target, event, window, cx)
                            })
                        })
                        .on_mouse_up(MouseButton::Right, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                                this.preview_mouse_up(&target, event, window, cx)
                            })
                        })
                        .on_mouse_up(MouseButton::Middle, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                                this.preview_mouse_up(&target, event, window, cx)
                            })
                        })
                        .on_mouse_up_out(MouseButton::Left, {
                            let target = target.clone();
                            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                                this.preview_mouse_up(&target, event, window, cx)
                            })
                        })
                        .on_mouse_move(cx.listener({
                            let target = target.clone();
                            move |this, event: &MouseMoveEvent, _, cx| {
                                this.preview_mouse_move(&target, event, cx)
                            }
                        }))
                        .on_scroll(cx.listener({
                            let target = target.clone();
                            move |this, event: &ScrollEvent, _, cx| {
                                this.preview_scroll(&target, event, cx)
                            }
                        }))
                        .on_key_up(cx.listener({
                            let target = target.clone();
                            move |this, event: &KeyUpEvent, _, cx| {
                                this.preview_key_up(&target, event, cx)
                            }
                        }))
                        .child(image)
                        .child(
                            canvas(
                                move |bounds, _, _| measure.set(Some(bounds)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0()
                            .size_full(),
                        );
                }
                return info.child(surface);
            }
            Some(View::Connecting) if matches!(source, Source::Device { .. }) => {
                "Connecting to device video…"
            }
            Some(View::Waiting) if matches!(source, Source::Device { .. }) => {
                "Waiting for device video…"
            }
            Some(View::Connecting) => "Connecting to browser preview…",
            Some(View::Waiting) => "Waiting for browser frames…",
            Some(View::Ended(message)) => *message,
            None if matches!(source, Source::Device { .. }) => {
                "Live device viewing is unavailable in this app."
            }
            None => "Connecting to browser preview…",
        };
        info = info.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(message),
        );
        info
    }

    pub(super) fn preview_key_intercept(&mut self, keystroke: &Keystroke, window: &Window) -> bool {
        let Some(target) = self.focused_browser_target(window) else {
            return false;
        };
        if !self.browser_can_operate(&target.thread.environment) {
            return false;
        }
        let Some(input) = preview_input::key_input(KeyAction::Down, keystroke) else {
            return false;
        };
        self.enqueue_preview_input(&target, input)
    }

    pub(super) fn focused_browser_target(&self, window: &Window) -> Option<BrowserTarget> {
        self.browser_views
            .visible
            .iter()
            .find_map(|(target, view)| view.input.focus.is_focused(window).then(|| target.clone()))
    }

    fn send_preview_control(
        &mut self,
        target: &BrowserTarget,
        release: bool,
        cx: &mut Context<Self>,
    ) {
        let input = if release {
            Input::ReleaseControl
        } else {
            Input::TakeControl
        };
        if self.enqueue_preview_input(target, input) {
            cx.notify();
        }
    }

    fn enqueue_preview_input(&mut self, target: &BrowserTarget, input: Input) -> bool {
        self.browser_views
            .visible
            .get_mut(target)
            .is_some_and(|view| view.feed.enqueue_input(input).is_some())
    }

    fn preview_mouse_down(
        &mut self,
        target: &BrowserTarget,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.browser_views.visible.get_mut(target) else {
            return;
        };
        let Some((button, bit)) = preview_input::mouse_button(event.button) else {
            return;
        };
        let frame = view.frame_size();
        let viewport = view.feed.viewport();
        let Some(point) = view.input.point(event.position, frame, viewport, true) else {
            return;
        };
        let buttons = view.input.buttons(view.feed.epoch()) | bit;
        let input = preview_input::mouse(
            MouseAction::Down,
            point,
            button,
            buttons,
            event.click_count,
            event.modifiers,
        );
        if let Some(queued) = view.feed.enqueue_input(input) {
            view.input.set_buttons(queued.epoch, buttons);
            if event.button == MouseButton::Left {
                window.focus(&view.input.focus, cx);
            }
            cx.stop_propagation();
        }
    }

    fn preview_mouse_up(
        &mut self,
        target: &BrowserTarget,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((button, bit)) = preview_input::mouse_button(event.button) else {
            return;
        };
        let Some(view) = self.browser_views.visible.get_mut(target) else {
            return;
        };
        // An outside release only matters for a press that started on the preview; otherwise it
        // would cancel clicks on the surrounding controls.
        let epoch = view.feed.epoch();
        let buttons = view.input.buttons(epoch);
        if buttons & bit == 0 {
            return;
        }
        let frame = view.frame_size();
        let viewport = view.feed.viewport();
        let point = view.input.point(event.position, frame, viewport, true);
        let buttons = buttons & !bit;
        view.input.set_buttons(epoch, buttons);
        let Some(point) = point else {
            return;
        };
        let input = preview_input::mouse(
            MouseAction::Up,
            point,
            button,
            buttons,
            event.click_count,
            event.modifiers,
        );
        if view.feed.enqueue_input(input).is_some() {
            cx.stop_propagation();
        }
    }

    fn preview_mouse_move(
        &mut self,
        target: &BrowserTarget,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.browser_views.visible.get_mut(target) else {
            return;
        };
        let frame = view.frame_size();
        let viewport = view.feed.viewport();
        let Some(point) = view.input.point(event.position, frame, viewport, false) else {
            return;
        };
        let buttons = view.input.buttons(view.feed.epoch());
        let input = preview_input::mouse(
            MouseAction::Move,
            point,
            preview_input::button_for_buttons(buttons),
            buttons,
            0,
            event.modifiers,
        );
        if view.feed.enqueue_input(input).is_some() {
            cx.stop_propagation();
        }
    }

    fn preview_scroll(
        &mut self,
        target: &BrowserTarget,
        event: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.browser_views.visible.get_mut(target) else {
            return;
        };
        let frame = view.frame_size();
        let Some(viewport) = view.feed.viewport() else {
            return;
        };
        let Some(point) = view
            .input
            .point(event.position, frame, Some(viewport), false)
        else {
            return;
        };
        let input = preview_input::wheel(point, event.delta, viewport, event.modifiers);
        if view.feed.enqueue_input(input).is_some() {
            cx.stop_propagation();
        }
    }

    fn preview_key_up(
        &mut self,
        target: &BrowserTarget,
        event: &KeyUpEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = preview_input::key_input(KeyAction::Up, &event.keystroke) else {
            return;
        };
        if self.enqueue_preview_input(target, input) {
            cx.stop_propagation();
        }
    }

    pub(super) fn floating_preview(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let thread = self.preview_thread()?;
        let source = self.previews.thread(&thread)?.floating()?.clone();
        let dock = self.right_panel_available();
        let icon = match source {
            Source::Browser(_) => Icons::Globe,
            Source::Device { .. } => Icons::Smartphone,
        };
        let theme = cx.theme();
        Some(
            h_flex()
                .id("floating-preview")
                .debug_selector(|| "floating-preview".to_owned())
                .absolute()
                .bottom(px(16.
                    + if self.linked_thread.is_none() {
                        self.composer_height.get()
                    } else {
                        0.
                    }))
                .right(px(16.))
                .items_start()
                .gap_2()
                .w(px(315.))
                .max_w_full()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_lg()
                .occlude()
                .child(
                    Icon::new(icon)
                        .size(px(16.))
                        .text_color(theme.muted_foreground),
                )
                .child(self.preview_info(&source, true, cx).flex_1().min_w_0())
                .when(dock, |card| {
                    card.child(
                        ghost_icon_button(
                            "dock-floating-preview",
                            Icon::new(Icons::PanelRight).size(px(14.)),
                            "Show in right panel".into(),
                            true,
                            cx,
                        )
                        .debug_selector(|| "dock-floating-preview".to_owned())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_preview_surface(source.clone(), cx)
                        })),
                    )
                })
                .child(
                    ghost_icon_button(
                        "close-floating-preview",
                        Icon::new(Icons::X).size(px(14.)),
                        "Close floating preview".into(),
                        true,
                        cx,
                    )
                    .debug_selector(|| "close-floating-preview".to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(previews) = this.previews.thread_mut(&thread) {
                            previews.dismiss();
                            cx.notify();
                        }
                    })),
                )
                .into_any_element(),
        )
    }
}
