use super::*;
use crate::preview::{Source, Thread, ThreadPreviews, Update};
use crate::preview_stream::{Feed, PreviewControl, View};
use gpui::{RenderImage, Task};
use right_panel::Active;
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq, Eq, Hash)]
struct BrowserTarget {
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
    control: Arc<Mutex<Option<PreviewControl>>>,
    sampled: View,
    _observe: Task<()>,
}

impl BrowserView {
    fn control(&self) -> Option<PreviewControl> {
        self.control.lock().ok().and_then(|current| current.clone())
    }
}

#[derive(Default)]
pub(super) struct BrowserViews {
    visible: HashMap<BrowserTarget, BrowserView>,
    unavailable: HashMap<BrowserTarget, &'static str>,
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

    pub(super) fn update_previews(
        &mut self,
        environment: &str,
        update: Update,
        cx: &mut Context<Self>,
    ) {
        if matches!(&update, Update::BrowserReset) {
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
                            .and_then(|previews| previews.browser_runtime(source))
                            .unwrap_or("server");
                        if runtime == "server" {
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
        self.browser_views
            .visible
            .retain(|target, _| wanted_browser.contains(target));
        self.browser_views
            .unavailable
            .retain(|target, _| wanted_desktop.contains(target));
        for target in &wanted_desktop {
            self.browser_views.unavailable.insert(
                target.clone(),
                "Desktop browser tabs are not available in this GPUI build.",
            );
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
            let (feed, mut receiver) = Feed::channel();
            let state = receiver.clone();
            let control = feed.control_handle();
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
                    .try_send(Action::ViewBrowserPreview {
                        environment_id: target.thread.environment.clone(),
                        thread_id: target.thread.id.clone(),
                        tab_id: target.tab.clone(),
                        interactive: self.browser_can_operate(&target.thread.environment),
                        feed: feed.clone(),
                    })
                    .is_ok()
            }) {
                feed.publish(View::Ended("Browser preview disconnected."));
            }
            self.browser_views.visible.insert(
                target,
                BrowserView {
                    state,
                    control,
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
            let state = receiver.clone();
            let control = feed.control_handle();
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
                    control,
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

    pub(super) fn preview_info(&self, source: &Source, floating: bool, cx: &App) -> gpui::Div {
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
        let browser_view = self
            .browser_target(&thread, source)
            .and_then(|target| self.browser_views.visible.get(&target));
        let device_view = self
            .device_target(&thread, source)
            .and_then(|target| self.device_views.visible.get(&target));
        if let Some(control) = browser_view.and_then(BrowserView::control) {
            let label = match (control.can_operate, control.controller.as_str()) {
                (false, _) => "Read-only",
                (true, "you") => "You have control",
                (true, "agent") => "Agent has control",
                (true, "another-viewer") => "Another viewer has control",
                _ => "Watching",
            };
            info = info.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            );
        }
        let view = match source {
            Source::Browser(_) => browser_view.map(|viewer| &viewer.sampled),
            Source::Device { .. } => device_view.map(|viewer| &viewer.sampled),
        };
        let unavailable = self
            .browser_target(&thread, source)
            .and_then(|target| self.browser_views.unavailable.get(&target).copied());
        let message = match view {
            Some(View::Frame(frame)) => {
                let selector = match (source, floating) {
                    (Source::Browser(_), true) => "floating-browser-frame",
                    (Source::Browser(_), false) => "docked-browser-frame",
                    (Source::Device { .. }, true) => "floating-device-frame",
                    (Source::Device { .. }, false) => "docked-device-frame",
                };
                let image = gpui::img(frame.clone()).size_full();
                return info.child(
                    div()
                        .id(selector)
                        .debug_selector(move || selector.to_owned())
                        .w_full()
                        .min_h_0()
                        .overflow_hidden()
                        .when(floating, |frame| frame.h(px(128.)))
                        .when(!floating, |frame| frame.flex_1())
                        .child(image),
                );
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
            None if unavailable.is_some() => unavailable.unwrap(),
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

    pub(super) fn floating_preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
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
