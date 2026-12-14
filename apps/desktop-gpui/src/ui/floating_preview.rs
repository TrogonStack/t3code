use super::*;
use crate::preview::{Source, Thread, ThreadPreviews, Update};
use right_panel::Active;

impl MainView {
    pub(super) fn preview_thread(&self) -> Option<Thread> {
        if self.pull_requests_open {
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

    pub(super) fn preview_info(&self, source: &Source, cx: &App) -> gpui::Div {
        let metadata = self
            .current_previews()
            .and_then(|previews| previews.metadata(source));
        div().children(metadata.map(|(label, status)| {
            let availability = match source {
                Source::Browser(_) => "Live browser viewing is unavailable in this app.",
                Source::Device { .. } => "Live device viewing is unavailable in this app.",
            };
            v_flex()
                .min_w_0()
                .gap_1()
                .child(div().truncate().text_sm().child(label.to_owned()))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(status),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(availability),
                )
        }))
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
                .child(self.preview_info(&source, cx).flex_1().min_w_0())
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
