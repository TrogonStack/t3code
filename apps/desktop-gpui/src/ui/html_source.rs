use super::html_artifact::Target;
use super::*;
use crate::html_source::{Reply, Source};
use gpui_component::Disableable as _;

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(cx: &mut gpui::VisualTestContext) {
        cx.update(|window, cx| {
            window.activate_window();
            window.draw(cx).clear(cx);
            window.run_next_frame_callbacks(cx);
        });
        cx.run_until_parked();
    }

    fn width(cx: &mut gpui::VisualTestContext, id: &'static str) -> f32 {
        f32::from(
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("{id} is painted"))
                .size
                .width,
        )
    }

    #[gpui::test]
    fn timeline_html_preview_width_follows_the_saved_mode(cx: &mut gpui::TestAppContext) {
        let (view, _calls, ref mut cx) =
            super::super::tests::view(cx, super::super::tests::connected(ShellView::default()));
        let entry = Entry {
            id: "html-width-row".to_owned(),
            kind: Kind::HtmlRender("width-html".into()),
            text: "Report".into(),
        };
        cx.update(|_, cx| {
            view.update(cx, |this, _cx| {
                this.selected_thread = Some("thread".to_owned());
                this.set_transcript("thread".to_owned(), Ok(vec![entry]));
            });
        });
        cx.update(|window, _| {
            window.resize(gpui::size(px(1600.), px(900.)));
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_chat_width(settings_appearance::ChatWidth::Comfortable, cx);
            });
        });
        let lane = "timeline-html-preview-html-width-row";
        for mode in settings_appearance::HtmlPreviewWidth::ALL {
            cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    this.set_html_preview_width(*mode, cx);
                });
            });
            draw(cx);
            let expected = match mode {
                settings_appearance::HtmlPreviewWidth::Chat => CHAT_CONTENT_WIDTH,
                settings_appearance::HtmlPreviewWidth::Wide => 1152.,
                settings_appearance::HtmlPreviewWidth::Full => {
                    let full = width(cx, lane);
                    assert!(full > 1152., "Full uses the wider lane ({full})");
                    full
                }
            };
            assert_eq!(width(cx, lane), expected);
        }
    }

    #[gpui::test]
    fn timeline_html_match_chat_follows_the_chat_width(cx: &mut gpui::TestAppContext) {
        let (view, _calls, ref mut cx) =
            super::super::tests::view(cx, super::super::tests::connected(ShellView::default()));
        let entry = Entry {
            id: "html-width-row".to_owned(),
            kind: Kind::HtmlRender("width-html".into()),
            text: "Report".into(),
        };
        cx.update(|_, cx| {
            view.update(cx, |this, _cx| {
                this.selected_thread = Some("thread".to_owned());
                this.set_transcript("thread".to_owned(), Ok(vec![entry]));
            });
        });
        cx.update(|window, cx| {
            window.resize(gpui::size(px(1600.), px(900.)));
            window.bounds_changed(cx);
        });
        let lane = "timeline-html-preview-html-width-row";
        let mut full = 0.;
        for chat in settings_appearance::ChatWidth::ALL {
            cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    this.set_chat_width(*chat, cx);
                    this.set_html_preview_width(settings_appearance::HtmlPreviewWidth::Chat, cx);
                });
            });
            draw(cx);
            let expected = match chat {
                settings_appearance::ChatWidth::Comfortable => 736.,
                settings_appearance::ChatWidth::Wide => 1152.,
                settings_appearance::ChatWidth::Full => {
                    full = width(cx, lane);
                    assert!(full > 1152., "Full uses the wider lane ({full})");
                    full
                }
            };
            assert_eq!(width(cx, lane), expected);
            assert_eq!(width(cx, "composer-box"), expected);
        }

        // Wide never narrows below a Full chat lane, and narrow windows clamp both to the lane.
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_html_preview_width(settings_appearance::HtmlPreviewWidth::Wide, cx);
            });
        });
        draw(cx);
        assert_eq!(width(cx, lane), full);
        cx.update(|window, cx| {
            window.resize(gpui::size(px(900.), px(780.)));
            window.bounds_changed(cx);
        });
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.set_chat_width(settings_appearance::ChatWidth::Wide, cx);
                this.set_html_preview_width(settings_appearance::HtmlPreviewWidth::Chat, cx);
            });
        });
        draw(cx);
        let narrow = width(cx, "composer-box");
        assert!(
            narrow < 1152.,
            "the narrow window clamps the lane ({narrow})"
        );
        assert_eq!(width(cx, lane), narrow);
    }

    #[gpui::test]
    fn timeline_html_can_widen_beside_the_details_card(cx: &mut gpui::TestAppContext) {
        use super::super::tests::{action_thread, connected, view};
        use settings_appearance::{ChatWidth, HtmlPreviewWidth};

        let mut thread = action_thread();
        thread.worktree_path = Some("/work/app".to_owned());
        let thread_id = thread.id.clone();
        let shell = ShellView {
            rows: vec![thread],
            ..ShellView::default()
        };
        let (view, _calls, ref mut cx) = view(cx, connected(shell));
        cx.update(|window, cx| {
            window.resize(gpui::size(px(2240.), px(900.)));
            window.bounds_changed(cx);
            view.update(cx, |this, cx| {
                this.selected_thread = Some(thread_id.clone());
                this.details_closed.remove(&thread_id);
                this.set_transcript(
                    thread_id,
                    Ok(vec![Entry {
                        id: "html-beside-details".to_owned(),
                        kind: Kind::HtmlRender("width-html".into()),
                        text: "Report".into(),
                    }]),
                );
                this.set_chat_width(ChatWidth::Comfortable, cx);
                this.set_html_preview_width(HtmlPreviewWidth::Chat, cx);
            });
        });
        draw(cx);

        let selector = "timeline-html-preview-html-beside-details";
        let composer = cx.debug_bounds("composer-box").expect("composer lane");
        let card = cx
            .debug_bounds("thread-details-card")
            .expect("details card");
        assert_eq!(
            cx.debug_bounds(selector).unwrap().size.width,
            composer.size.width
        );
        for mode in [HtmlPreviewWidth::Wide, HtmlPreviewWidth::Full] {
            cx.update(|_, cx| view.update(cx, |this, cx| this.set_html_preview_width(mode, cx)));
            draw(cx);
            let preview = cx.debug_bounds(selector).expect("HTML preview lane");
            assert!(preview.right() < card.left());
            assert!(f32::from(preview.size.width) >= 1152.);
            if mode == HtmlPreviewWidth::Full {
                assert!(f32::from(preview.size.width) > 1152.);
            }
            let next_composer = cx.debug_bounds("composer-box").expect("composer lane");
            assert_eq!(next_composer.origin.x, composer.origin.x);
            assert_eq!(next_composer.size.width, composer.size.width);
        }
    }

    #[gpui::test]
    fn html_source_stays_on_its_owning_environment_and_cancels_on_replacement(
        cx: &mut gpui::TestAppContext,
    ) {
        let (view, primary_calls, ref mut cx) =
            super::super::tests::view(cx, super::super::tests::connected(ShellView::default()));
        let (sender, linked_calls) = async_channel::unbounded();
        let linked = "linked-html-source";
        crate::environments::set_sender_for_test(linked, Some(sender));
        let entry = Entry {
            id: "same-item".to_owned(),
            kind: Kind::HtmlRender("same-attachment-html".into()),
            text: "Report".into(),
        };
        let primary_target = Target {
            environment: "primary-real".to_owned(),
            thread: "same-thread".to_owned(),
            item: entry.id.clone(),
            attachment: "same-attachment-html".into(),
        };
        let linked_target = Target {
            environment: linked.to_owned(),
            ..primary_target.clone()
        };
        let take_source = |calls: &async_channel::Receiver<Action>, target: &Target| {
            std::iter::from_fn(|| calls.try_recv().ok())
                .find_map(|action| match action {
                    Action::FetchHtmlSource {
                        environment_id,
                        thread_id,
                        attachment_id,
                        reply,
                    } => {
                        assert_eq!(environment_id, target.environment);
                        assert_eq!(thread_id, target.thread);
                        assert_eq!(attachment_id, target.attachment);
                        Some(reply)
                    }
                    _ => None,
                })
                .expect("source request")
        };
        let open_fallback = |cx: &mut gpui::VisualTestContext,
                             calls: &async_channel::Receiver<Action>,
                             target: &Target,
                             surface: TranscriptSurface| {
            draw(cx);
            if cfg!(target_os = "macos") {
                let reply = std::iter::from_fn(|| calls.try_recv().ok())
                    .find_map(|action| match action {
                        Action::FetchHtmlArtifact {
                            environment_id,
                            thread_id,
                            attachment_id,
                            reply,
                        } => {
                            assert_eq!(environment_id, target.environment);
                            assert_eq!(thread_id, target.thread);
                            assert_eq!(attachment_id, target.attachment);
                            Some(reply)
                        }
                        _ => None,
                    })
                    .expect("mounted preview requests its own artifact");
                reply.finish(None);
                cx.run_until_parked();
                cx.update(|_, cx| {
                    let preview = &view.read(cx).html_artifacts[&(target.clone(), surface)];
                    assert!(matches!(
                        preview.view,
                        super::super::html_artifact::View::Failed
                    ));
                });
            }
            cx.update(|_, cx| {
                view.update(cx, |this, cx| this.toggle_html_source(target.clone(), cx))
            });
            let text = format!("<p>{surface:?} source</p>");
            take_source(calls, target).finish(Some(Source {
                text: text.clone(),
                truncated: false,
            }));
            cx.run_until_parked();
            draw(cx);
            cx.update(|_, cx| {
                view.update(cx, |this, cx| {
                    let preview = this.html_source.as_ref().expect("loaded fallback");
                    assert_eq!(&preview.target, target);
                    assert!(matches!(&preview.view, View::Ready(source) if source.text == text));
                    // Reopen the source and leave the new request pending for the cancellation check.
                    this.toggle_html_source(target.clone(), cx);
                    this.toggle_html_source(target.clone(), cx);
                });
            });
            take_source(calls, target)
        };
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.selected_thread = Some(primary_target.thread.clone());
                this.set_transcript(primary_target.thread.clone(), Ok(vec![entry.clone()]));
                this.toggle_html_source(primary_target.clone(), cx);
                assert!(this.html_source.is_none());
                this.session_permissions.insert(
                    primary_target.environment.clone(),
                    PermissionState::granted(ScopeRequirement::OrchestrationRead),
                );
                cx.notify();
            })
        });
        let primary_reply = open_fallback(
            cx,
            &primary_calls,
            &primary_target,
            TranscriptSurface::Attached,
        );
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.session_permissions.insert(
                    linked_target.environment.clone(),
                    PermissionState::granted(ScopeRequirement::OrchestrationRead),
                );
                assert!(this.open_linked_thread_in_panel(
                    linked,
                    &linked_target.thread,
                    window,
                    cx
                ));
                this.set_linked_transcript(linked, &linked_target.thread, Ok(vec![entry.clone()]));
                let (environment, thread, ..) = this
                    .html_source_thread(TranscriptSurface::SidePanel)
                    .unwrap();
                assert_eq!(
                    (environment, thread),
                    (linked, linked_target.thread.as_str())
                );
            })
        });
        let panel_reply = open_fallback(
            cx,
            &linked_calls,
            &linked_target,
            TranscriptSurface::SidePanel,
        );
        cx.update(|_, cx| {
            view.update(cx, |this, _| this.close_panel_linked_thread());
        });
        cx.run_until_parked();
        assert!(panel_reply.is_closed());

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                assert!(this.open_linked_thread(linked, &linked_target.thread, window, cx));
                this.set_linked_transcript(linked, &linked_target.thread, Ok(vec![entry.clone()]));
                this.toggle_html_source(primary_target.clone(), cx);
            })
        });
        let linked_reply =
            open_fallback(cx, &linked_calls, &linked_target, TranscriptSurface::Linked);
        cx.run_until_parked();
        assert!(primary_reply.is_closed());
        assert!(
            std::iter::from_fn(|| primary_calls.try_recv().ok())
                .all(|action| !matches!(action, Action::FetchHtmlSource { .. }))
        );

        cx.update(|_, cx| {
            view.update(cx, |this, _| {
                this.set_linked_transcript(
                    linked,
                    &linked_target.thread,
                    Ok(vec![Entry {
                        kind: Kind::HtmlRender("replacement-html".into()),
                        ..entry
                    }]),
                );
            })
        });
        cx.run_until_parked();
        assert!(linked_reply.is_closed());
        assert!(cx.update(|_, cx| view.read(cx).html_source.is_none()));

        let replacement = Target {
            attachment: "replacement-html".into(),
            ..linked_target
        };
        cx.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.toggle_html_source(replacement.clone(), cx)
            });
        });
        let reply = take_source(&linked_calls, &replacement);
        reply.finish(Some(Source {
            text: "<p>Raw source</p>".to_owned(),
            truncated: false,
        }));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let preview = view.read(cx).html_source.as_ref().expect("loaded preview");
            assert!(
                matches!(&preview.view, View::Ready(source) if source.text == "<p>Raw source</p>")
            );
        });
        crate::environments::set_sender_for_test(linked, None);
    }
}

enum View {
    Loading { _task: gpui::Task<()> },
    Ready(Source),
    Failed,
}

pub(super) struct Preview {
    target: Target,
    view: View,
}

impl MainView {
    pub(super) fn html_source_thread(
        &self,
        surface: TranscriptSurface,
    ) -> Option<(&str, &str, &[Entry], &ListState)> {
        let (linked, list) = match surface {
            TranscriptSurface::Linked => {
                (self.linked_thread.as_ref()?, &self.linked_transcript_list)
            }
            TranscriptSurface::SidePanel => (
                self.panel_linked_thread.as_ref()?,
                &self.panel_linked_transcript_list,
            ),
            TranscriptSurface::Attached => {
                if self.linked_thread.is_some() || self.pull_requests_open || self.issues_open {
                    return None;
                }
                let Status::Connected { environment_id, .. } = &self.status else {
                    return None;
                };
                let transcript = self.transcript.as_ref()?;
                return (self.selected_thread.as_ref() == Some(&transcript.id)).then_some((
                    environment_id,
                    &transcript.id,
                    transcript.result.as_ref().ok()?,
                    &self.transcript_list,
                ));
            }
        };
        Some((
            &linked.environment,
            &linked.thread_id,
            linked.transcript.as_ref()?.as_ref().ok()?,
            list,
        ))
    }

    pub(super) fn html_source_row_index(&self, target: &Target) -> Option<(&ListState, usize)> {
        [TranscriptSurface::Attached, TranscriptSurface::Linked, TranscriptSurface::SidePanel]
            .into_iter()
            .filter_map(|surface| self.html_source_thread(surface))
            .filter(|(environment, thread, _, _)| *environment == target.environment && *thread == target.thread)
            .find_map(|(_, _, entries, list)| {
                let index = entries.iter().position(|entry| {
                    entry.id == target.item
                    && matches!(&entry.kind, Kind::HtmlRender(reference) if reference.attachment == target.attachment)
                })?;
                Some((list, index))
            })
    }

    pub(super) fn reconcile_html_source(&mut self) {
        self.reconcile_html_artifacts();
        if self
            .html_source
            .as_ref()
            .is_some_and(|preview| self.html_source_row_index(&preview.target).is_none())
        {
            self.html_source = None;
        }
    }

    pub(super) fn clear_html_source(&mut self) {
        if let Some(previous) = self.html_source.take()
            && let Some((list, index)) = self.html_source_row_index(&previous.target)
        {
            list.remeasure_items(index..index + 1);
        }
    }

    pub(super) fn clear_html_previews(&mut self) {
        self.clear_html_source();
        self.clear_html_artifacts();
    }

    pub(super) fn clear_html_source_on(&mut self, environment: &str) {
        self.clear_html_artifacts_on(environment);
        if self
            .html_source
            .as_ref()
            .is_some_and(|preview| preview.target.environment == environment)
        {
            self.clear_html_source();
        }
    }

    pub(super) fn set_html_preview_width(
        &mut self,
        width: settings_appearance::HtmlPreviewWidth,
        cx: &mut Context<Self>,
    ) {
        if self.html_preview_width == width {
            return;
        }
        self.html_preview_width = width;
        for list in [
            &self.transcript_list,
            &self.linked_transcript_list,
            &self.panel_linked_transcript_list,
        ] {
            let count = list.item_count();
            if count > 0 {
                list.remeasure_items(0..count);
            }
        }
        cx.notify();
    }

    pub(super) fn can_view_html_source(&self, environment: &str) -> bool {
        self.session_permissions
            .get(environment)
            .is_some_and(|permission| permission.grants(ScopeRequirement::OrchestrationRead))
    }

    fn toggle_html_source(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.html_source.as_ref().is_some_and(|preview| {
            preview.target == target && !matches!(preview.view, View::Failed)
        }) {
            self.clear_html_source();
            return cx.notify();
        }
        if !self.can_view_html_source(&target.environment)
            || self.html_source_row_index(&target).is_none()
        {
            return;
        }
        self.clear_html_source();
        let sender = if matches!(&self.status, Status::Connected { environment_id, .. } if environment_id == &target.environment)
        {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(&target.environment)
        };
        let (reply, receiver) = Reply::channel();
        let sent = sender.is_some_and(|sender| {
            sender
                .try_send(Action::FetchHtmlSource {
                    environment_id: target.environment.clone(),
                    thread_id: target.thread.clone(),
                    attachment_id: target.attachment.clone(),
                    reply,
                })
                .is_ok()
        });
        let view = if sent {
            let target = target.clone();
            View::Loading {
                _task: cx.spawn(async move |view, cx| {
                    let source = receiver.recv().await.ok().flatten();
                    view.update(cx, |this, cx| this.finish_html_source(&target, source, cx))
                        .ok();
                }),
            }
        } else {
            View::Failed
        };
        self.html_source = Some(Preview { target, view });
        self.remeasure_html_source(cx);
    }

    fn finish_html_source(
        &mut self,
        target: &Target,
        source: Option<Source>,
        cx: &mut Context<Self>,
    ) {
        if let Some(preview) = self
            .html_source
            .as_mut()
            .filter(|preview| &preview.target == target)
        {
            preview.view = source.map_or(View::Failed, View::Ready);
            self.remeasure_html_source(cx);
        }
    }

    fn remeasure_html_source(&self, cx: &mut Context<Self>) {
        if let Some(preview) = &self.html_source
            && let Some((list, index)) = self.html_source_row_index(&preview.target)
        {
            list.remeasure_items(index..index + 1);
        }
        cx.notify();
    }

    pub(super) fn html_source_row(
        &mut self,
        entry: &Entry,
        reference: &crate::html_artifact::Reference,
        surface: TranscriptSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let title = entry.text.to_string();
        let artifact = self.html_artifact_element(entry, reference, surface, window, cx);
        let target = self
            .html_source_thread(surface)
            .map(|(environment, thread, _, _)| Target {
                environment: environment.to_owned(),
                thread: thread.to_owned(),
                item: entry.id.clone(),
                attachment: reference.attachment.clone(),
            });
        let shown = target.as_ref().and_then(|target| {
            self.html_source
                .as_ref()
                .filter(|preview| &preview.target == target)
                .map(|preview| &preview.view)
        });
        let (label, detail) = match shown {
            Some(View::Loading { .. }) => ("Cancel", Some("Loading HTML source…")),
            Some(View::Ready(source)) => (
                "Hide source",
                source
                    .truncated
                    .then_some("Showing the first 16 KiB of the HTML source."),
            ),
            Some(View::Failed) => (
                "Retry",
                Some("Could not load HTML source from this environment."),
            ),
            None => ("View HTML source", None),
        };
        let theme = cx.theme();
        let (border, muted, mono) = (
            theme.border,
            theme.muted_foreground,
            theme.mono_font_family.clone(),
        );
        let item_id = gpui::ElementId::from(SharedString::from(entry.id.clone()));
        let toggle = target.map(|target| {
            Button::new((item_id.clone(), "html-source-toggle"))
                .small()
                .ghost()
                .label(label)
                .disabled(!self.can_view_html_source(&target.environment))
                .on_click(
                    cx.listener(move |this, _, _, cx| this.toggle_html_source(target.clone(), cx)),
                )
        });
        v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .rounded(px(8.))
            .border_1()
            .border_color(border)
            .px_3()
            .py_2()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(div().min_w_0().truncate().text_sm().child(title))
                    .children(toggle),
            )
            .children(detail.map(|detail| div().text_xs().text_color(muted).child(detail)))
            .children(artifact)
            .when_some(shown, |row, view| match view {
                View::Ready(source) => row.child(
                    div()
                        .id((item_id, "html-source-text"))
                        .w_full()
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .text_xs()
                        .font_family(mono)
                        .child(source.text.clone()),
                ),
                _ => row,
            })
    }
}
