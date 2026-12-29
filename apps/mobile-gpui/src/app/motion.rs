use super::*;
use gpui::{BackGestureEvent, Div};
use std::time::Instant;

pub(super) struct Transition {
    front: Screen,
    behind: Screen,
    direction: f32,
    phase: Phase,
}

enum Phase {
    Drag(f32),
    Slide {
        start: Instant,
        from: f32,
        pop: bool,
    },
    Tab(Instant),
}

impl Phase {
    // Displacement is the fraction of the front page that is offscreen.
    fn displacement(&self, now: Instant) -> f32 {
        let (start, from, to, seconds) = match *self {
            Self::Drag(progress) => return progress,
            Self::Tab(start) => (start, 1., 0., 0.17),
            Self::Slide { start, from, pop } => {
                let to = if pop { 1. } else { 0. };
                (start, from, to, 0.28 * (to - from).abs().sqrt())
            }
        };
        let t = (now.duration_since(start).as_secs_f32() / seconds.max(0.001)).min(1.);
        to + (from - to) * (1. - t).powi(3)
    }

    fn done(&self, now: Instant) -> bool {
        match self {
            Self::Drag(_) => false,
            Self::Slide { pop: true, .. } => self.displacement(now) >= 1.,
            _ => self.displacement(now) <= 0.,
        }
    }
}

impl Screen {
    fn layer_id(&self) -> &'static str {
        match self {
            Self::Connect => "connect-page",
            Self::List => "threads-page",
            Self::Projects => "projects-page",
            Self::Usage => "usage-page",
            Self::UsageAccount(_) => "usage-account-page",
            Self::Settings => "settings-page",
            Self::SettingsPage(page) => page.key(),
            Self::ChooseProject => "choose-project-page",
            Self::New { .. } => "new-page",
            Self::Thread { .. } => "thread-page",
            Self::Review => "review-page",
            Self::Terminal => "terminal-page",
            Self::Files(_) => "files-page",
        }
    }

    fn same_page(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Thread { owner, id, .. },
                Self::Thread {
                    owner: b,
                    id: other_id,
                    ..
                },
            ) => owner == b && id == other_id,
            _ => self == other,
        }
    }
}

#[cfg(test)]
pub(super) struct TestSafeArea(pub(super) gpui::Edges<gpui::Pixels>);

#[cfg(test)]
impl gpui::Global for TestSafeArea {}

pub(super) fn safe_area(window: &Window, _cx: &gpui::App) -> gpui::Edges<gpui::Pixels> {
    #[cfg(test)]
    if let Some(area) = _cx.try_global::<TestSafeArea>() {
        return area.0;
    }
    window.insets().safe_area
}

pub(super) fn bottom_inset(window: &Window, cx: &gpui::App) -> gpui::Pixels {
    safe_area(window, cx).bottom.max(window.insets().ime.bottom)
}

pub(super) fn reduce_motion(cx: &gpui::App) -> bool {
    cx.reduce_motion() || crate::phone::reduce_motion()
}

impl App {
    pub(super) fn show_screen(&mut self, screen: Screen, cx: &Context<Self>) {
        self.thread_menu = None;
        self.swipe.clear();
        self.thread_settings.sheet = None;
        self.review.closed();
        self.files.close();
        self.stop_preview();
        self.terminal.close();
        let old = std::mem::replace(&mut self.screen, screen);
        self.transition = None;
        if reduce_motion(cx)
            || old.same_page(&self.screen)
            || matches!(
                old,
                Screen::Thread { .. } | Screen::New { .. } | Screen::Connect
            )
        {
            return;
        }
        let start = cx.background_executor().now();
        let (phase, direction) = match (old.tab(), self.screen.tab()) {
            (Some(from), Some(to)) => (Phase::Tab(start), (to - from).signum() as f32),
            _ => (
                Phase::Slide {
                    start,
                    from: 1.,
                    pop: false,
                },
                1.,
            ),
        };
        self.transition = Some(Transition {
            front: self.screen.clone(),
            behind: old,
            direction,
            phase,
        });
    }

    /// Slides the page on top in over the one it now covers.
    pub(super) fn slide_in(&mut self, behind: Screen, cx: &Context<Self>) {
        self.transition = (!reduce_motion(cx)).then(|| Transition {
            front: self.face(),
            behind,
            direction: 1.,
            phase: Phase::Slide {
                start: cx.background_executor().now(),
                from: 1.,
                pop: false,
            },
        });
    }

    fn back_target(&self) -> Option<Screen> {
        if let Some(under) = self.under_files() {
            return Some(under);
        }
        if self.terminal.is_open() {
            return Some(self.screen.clone());
        }
        if self.pending.is_some() || self.environments.is_empty() {
            return None;
        }
        if self.reviewing() {
            return Some(self.screen.clone());
        }
        match self.screen {
            Screen::List => None,
            Screen::New { .. } | Screen::Thread { .. } if self.draft.has_menu() => None,
            // Cancel an in-flight connection before a late Connected event can win the race.
            Screen::Connect if self.connecting.is_some() => None,
            Screen::Settings | Screen::SettingsPage(_) => self.settings_parent(),
            Screen::Usage if self.usage.picker => None,
            Screen::UsageAccount(_) => Some(Screen::Usage),
            _ => Some(Screen::List),
        }
    }

    fn commit_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pop_files(window, cx) {
        } else if self.terminal.is_open() {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
            self.terminal.close();
            cx.notify();
        } else if self.reviewing() {
            self.review.closed();
            cx.notify();
        } else if matches!(self.screen, Screen::New { .. } | Screen::Thread { .. })
            && self.draft.dismiss_menu()
        {
            cx.notify();
        } else if self.screen == Screen::List {
            if self.dismiss_snooze(cx) {
            } else if self.thread_menu.take().is_some() {
                cx.notify();
            } else if self.search.is_some() {
                self.cancel_search(window, cx);
            }
        } else if self.screen == Screen::Usage && self.usage.picker {
            self.usage.picker = false;
            cx.notify();
        } else {
            self.finish_back(window, cx);
        }
    }

    pub(super) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release(0., 1., true, window, cx);
    }

    fn release(
        &mut self,
        from: f32,
        direction: f32,
        pop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.transition = None;
        if let Some(behind) = self.back_target()
            && !reduce_motion(cx)
            && from != if pop { 1. } else { 0. }
        {
            self.transition = Some(Transition {
                front: self.face(),
                behind,
                direction,
                phase: Phase::Slide {
                    start: cx.background_executor().now(),
                    from,
                    pop,
                },
            });
        } else if pop {
            self.commit_back(window, cx);
        }
        cx.notify();
    }

    pub(super) fn back_gesture(
        &mut self,
        event: &BackGestureEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .transition
            .as_ref()
            .is_some_and(|motion| matches!(motion.phase, Phase::Slide { .. }))
        {
            return;
        }
        let direction = if event.start_position.x > window.viewport_size().width / 2. {
            -1.
        } else {
            1.
        };
        let progress = event.progress.clamp(0., 1.);
        match event.phase {
            BackGesturePhase::Started => {}
            BackGesturePhase::Progressed => {
                if let Some(Transition {
                    phase: Phase::Drag(value),
                    ..
                }) = &mut self.transition
                {
                    *value = progress;
                    cx.notify();
                } else if let Some(behind) = self.back_target()
                    && !reduce_motion(cx)
                {
                    self.transition = Some(Transition {
                        front: self.face(),
                        behind,
                        direction,
                        phase: Phase::Drag(progress),
                    });
                    cx.notify();
                }
            }
            BackGesturePhase::Committed | BackGesturePhase::Cancelled => {
                self.release(
                    progress,
                    direction,
                    event.phase == BackGesturePhase::Committed,
                    window,
                    cx,
                );
            }
        }
    }

    pub(super) fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        if matches!(
            self.transition,
            Some(Transition {
                phase: Phase::Drag(_),
                ..
            })
        ) {
            self.transition = None;
            cx.notify();
        }
    }

    fn advance_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(motion) = &self.transition else {
            return;
        };
        if motion.phase.done(cx.background_executor().now()) || reduce_motion(cx) {
            let pop = matches!(motion.phase, Phase::Slide { pop: true, .. })
                && motion.front.same_page(&self.face())
                && self.back_target().as_ref() == Some(&motion.behind);
            self.transition = None;
            if pop {
                self.commit_back(window, cx);
            }
        }
        cx.notify();
    }

    // UIKit stays attached for tab selection, including rapid consecutive taps.
    // A sliding page or modal backdrop must cover the bar and own all its touches.
    pub(super) fn dock_interactive(&self) -> bool {
        (self.screen.tab().is_some() || self.screen == Screen::ChooseProject)
            && self
                .transition
                .as_ref()
                .is_none_or(|t| matches!(t.phase, Phase::Tab(_)))
            && self.thread_menu.is_none()
            && !self.swipe.has_menu()
            && !(self.screen == Screen::Usage && self.usage.picker)
    }

    #[cfg(any(target_os = "ios", test))]
    pub(super) fn shows_native_thread_controls(&self) -> bool {
        self.screen == Screen::List && self.dock_interactive()
    }

    fn page(
        &mut self,
        screen: &Screen,
        tab_offset: f32,
        glass: bool,
        native_tabs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let content = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .left(px(tab_offset * 18.))
            .opacity(1. - 0.55 * tab_offset.abs());
        let body = match screen {
            Screen::Connect => content.child(self.connect_screen(window, cx)),
            Screen::List => self.list_screen(content, cx),
            Screen::Settings => content.child(self.settings_screen(None, cx)),
            Screen::SettingsPage(page) => content.child(self.settings_screen(Some(*page), cx)),
            Screen::Usage => content.child(self.usage_screen(window, cx)),
            Screen::UsageAccount(selection) => {
                content.child(self.usage_account_screen(selection, glass, window, cx))
            }
            Screen::Thread { owner, title, .. } => {
                content.child(self.thread_screen(*owner, title.clone(), glass, window, cx))
            }
            Screen::Review => content.child(self.review_screen(glass, window, cx)),
            Screen::Terminal => content.child(self.terminal_screen(glass, window, cx)),
            Screen::New { .. } => content.child(self.new_thread_screen(window, cx)),
            Screen::Files(index) => content.child(self.files_screen(*index, glass, window, cx)),
            _ => content.child(self.navigation_screen(screen, cx)),
        };
        let bg = self.settings.prefs.appearance.palette().bg;
        let previous_tab = self
            .transition
            .as_ref()
            .filter(|motion| matches!(motion.phase, Phase::Tab(_)))
            .map(|motion| (&motion.behind, tab_offset.abs()));
        // These scroll under the status bar and the home indicator. Usage keeps its dock and menus inside.
        let full_bleed = matches!(
            screen,
            Screen::Usage
                | Screen::UsageAccount(_)
                | Screen::Thread { .. }
                | Screen::Review
                | Screen::Terminal
                | Screen::Files(_)
        );
        let safe = safe_area(window, cx);
        let below = match screen {
            Screen::Thread { .. } | Screen::Terminal | Screen::Files(_) => bottom_inset(window, cx),
            _ => safe.bottom,
        };
        let over = |d: gpui::Stateful<Div>, child: gpui::AnyElement| {
            if full_bleed {
                d.child(
                    div()
                        .absolute()
                        .top(safe.top)
                        .bottom(safe.bottom)
                        .left_0()
                        .w_full()
                        .child(child),
                )
            } else {
                d.child(child)
            }
        };
        div()
            .id(screen.layer_id())
            .absolute()
            .bg(rgb(bg))
            .overflow_hidden()
            .map(|d| {
                if full_bleed {
                    d.top(-safe.top).bottom(-below).w_full()
                } else {
                    d.top_0().size_full()
                }
            })
            .child(body)
            .when(
                !native_tabs && (screen.tab().is_some() || matches!(screen, Screen::ChooseProject)),
                |d| {
                    let tabs = self.tabs(screen, previous_tab, glass, cx);
                    over(d, tabs.into_any_element())
                },
            )
            .when_some(
                self.thread_menu
                    .as_ref()
                    .filter(|_| *screen == Screen::List),
                |d, menu| d.child(self.thread_filter_menu(menu, glass, cx)),
            )
            .when(*screen == Screen::List, |d| {
                d.children(self.snooze_menu(cx))
            })
            .when(*screen == Screen::Usage && self.usage.picker, |d| {
                over(d, self.usage_menu(cx).into_any_element())
            })
    }

    pub(super) fn navigation_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.media.begin_frame(window, cx);
        self.fill_shelf(window, cx);
        self.swipe.resize(f32::from(window.viewport_size().width));
        if self.swipe.moving() {
            cx.on_next_frame(window, Self::advance_swipes);
        }
        if self
            .transition
            .as_ref()
            .is_some_and(|motion| !motion.front.same_page(&self.face()))
        {
            self.transition = None;
        }
        #[cfg(all(target_os = "ios", not(test)))]
        if !self.shows_native_thread_controls() {
            let preserve = self.screen.tab().is_some() && self.dock_interactive();
            native_controls::hide(window, preserve);
        }
        #[cfg(all(target_os = "ios", not(test)))]
        if !self.shows_native_usage_filter() {
            native_controls::hide_usage(window);
        }
        #[cfg(all(target_os = "ios", not(test)))]
        if !self.shows_native_usage_header() {
            native_controls::hide_usage_header(window);
        }
        #[cfg(all(target_os = "ios", not(test)))]
        if !self.shows_native_thread_header() {
            native_controls::hide_thread_header(window);
        }
        let mut root = div()
            .relative()
            .child(glass::Layer::Begin.element())
            .flex_1()
            .min_h_0()
            .when(self.transition.is_some(), |d| {
                d.debug_selector(|| "moving-page".into())
            });
        let mut offset = px(0.);
        let mut tab_offset = 0.;
        let mut sliding = false;
        if let Some(motion) = &self.transition {
            if !matches!(motion.phase, Phase::Drag(_)) {
                cx.on_next_frame(window, Self::advance_motion);
            }
            let fraction = motion.phase.displacement(cx.background_executor().now());
            if matches!(motion.phase, Phase::Tab(_)) {
                tab_offset = fraction * motion.direction;
            } else {
                sliding = true;
                let width = window.viewport_size().width * motion.direction;
                offset = width * fraction;
                let behind = motion.behind.clone();
                let parent = self
                    .page(&behind, 0., false, false, window, cx)
                    .left(width * (-0.28 * (1. - fraction)))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(gpui::black().opacity(0.22 * (1. - fraction))),
                    );
                root = root.child(parent);
            }
        }
        // A UIKit overlay would cover the incoming page during a slide or a GPUI popup.
        let glass = !sliding
            && !(self.screen == Screen::Usage && self.usage.picker)
            && !self.covers_thread()
            && glass::available(window, cx);
        let native_tabs = self.dock_interactive() && glass::native_tabs(window, cx);
        #[cfg(all(target_os = "ios", not(test)))]
        if !native_tabs {
            glass::native::hide_tabs(window);
        }
        let front = self
            .page(&self.face(), tab_offset, glass, native_tabs, window, cx)
            .left(offset);
        let overlays = [
            self.queue_sheet(window, cx),
            self.context_sheet(window, cx),
            self.thread_settings_sheet(window, cx),
            self.thread_sheet(window, cx),
            self.panel_sheet(window, cx),
            self.app_screen(window, cx),
            self.popup_view(window, cx),
        ];
        let covered = overlays.iter().any(Option::is_some);
        let (above, below) = (safe_area(window, cx).top, bottom_inset(window, cx));
        // GPUI hit-tests the original edge point on every event. Keep the listener stationary.
        root.child(self.swipe_listener(cx))
            .child(front)
            .when(native_tabs, |d| d.child(self.native_tab_bar().element()))
            .child(glass::Layer::End.element())
            .child(super::artifact::end_frame())
            .children(self.clips.end_frame())
            .map(|d| {
                if sliding {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .occlude()
                            .on_back_gesture(cx.listener(Self::back_gesture)),
                    )
                } else if (self.screen != Screen::List || self.search.is_some())
                    && (self.pending.is_none() || self.files.is_open() || self.terminal.is_open())
                    && !covered
                    && !(self.screen == Screen::Connect && self.environments.is_empty())
                {
                    d.on_back_gesture(cx.listener(Self::back_gesture))
                } else {
                    d
                }
            })
            .children(self.saved_toast())
            .when(covered, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(-above)
                        .bottom(-below)
                        .left_0()
                        .w_full()
                        .children(overlays.into_iter().flatten()),
                )
            })
    }
}
