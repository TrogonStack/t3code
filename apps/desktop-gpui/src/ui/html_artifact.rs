use super::*;
use crate::html_artifact::{Artifact, Reference};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Target {
    pub(super) environment: String,
    pub(super) thread: String,
    pub(super) item: String,
    pub(super) attachment: Arc<str>,
}

#[cfg(target_os = "macos")]
type NativeArtifact = crate::html_artifact::ArtifactWebView;
#[cfg(not(target_os = "macos"))]
type NativeArtifact = ();

pub(super) enum View {
    Loading {
        _task: gpui::Task<()>,
    },
    Ready {
        artifact: Artifact,
        native: Option<NativeArtifact>,
    },
    Failed,
}

pub(super) struct Preview {
    pub(super) target: Target,
    pub(super) surface: TranscriptSurface,
    pub(super) view: View,
}

impl MainView {
    fn artifact_target(
        &self,
        entry: &Entry,
        reference: &Reference,
        surface: TranscriptSurface,
    ) -> Option<Target> {
        self.html_source_thread(surface)
            .map(|(environment, thread, _, _)| Target {
                environment: environment.to_owned(),
                thread: thread.to_owned(),
                item: entry.id.clone(),
                attachment: reference.attachment.clone(),
            })
    }

    fn sender_for_html_artifact(&self, environment: &str) -> Option<ActionSender> {
        if matches!(&self.status, Status::Connected { environment_id, .. } if environment_id == environment)
        {
            Some(self.actions.clone())
        } else {
            crate::environments::sender(environment)
        }
    }

    fn ensure_html_artifact(
        &mut self,
        target: &Target,
        surface: TranscriptSurface,
        cx: &mut Context<Self>,
    ) {
        let key = (target.clone(), surface);
        if self.html_artifacts.contains_key(&key)
            || !self.can_view_html_source(&target.environment)
            || cfg!(not(target_os = "macos"))
        {
            return;
        }
        let (reply, receiver) = crate::html_artifact::Reply::channel();
        let sent = self
            .sender_for_html_artifact(&target.environment)
            .is_some_and(|sender| {
                sender
                    .try_send(Action::FetchHtmlArtifact {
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
                    let artifact = receiver.recv().await.ok().flatten();
                    view.update(cx, |this, cx| {
                        this.finish_html_artifact(&target, surface, artifact, cx)
                    })
                    .ok();
                }),
            }
        } else {
            View::Failed
        };
        self.html_artifacts.insert(
            key,
            Preview {
                target: target.clone(),
                surface,
                view,
            },
        );
    }

    fn finish_html_artifact(
        &mut self,
        target: &Target,
        surface: TranscriptSurface,
        artifact: Option<Artifact>,
        cx: &mut Context<Self>,
    ) {
        let Some(preview) = self
            .html_artifacts
            .get_mut(&(target.clone(), surface))
            .filter(|preview| &preview.target == target && preview.surface == surface)
        else {
            return;
        };
        preview.view = match artifact {
            Some(artifact) => View::Ready {
                artifact,
                native: None,
            },
            None => View::Failed,
        };
        if let Some((list, index)) = self.artifact_row_index(target, surface) {
            list.remeasure_items(index..index + 1);
        }
        cx.notify();
    }

    fn artifact_row_index(
        &self,
        target: &Target,
        surface: TranscriptSurface,
    ) -> Option<(&ListState, usize)> {
        let (environment, thread, entries, list) = self.html_source_thread(surface)?;
        if environment != target.environment || thread != target.thread {
            return None;
        }
        let index = entries.iter().position(|entry| {
            entry.id == target.item
                && matches!(&entry.kind, Kind::HtmlRender(reference) if reference.attachment == target.attachment)
        })?;
        Some((list, index))
    }

    pub(super) fn reconcile_html_artifacts(&mut self) {
        let stale: Vec<_> = self
            .html_artifacts
            .keys()
            .filter(|(target, surface)| self.artifact_row_index(target, *surface).is_none())
            .cloned()
            .collect();
        for target in stale {
            self.html_artifacts.remove(&target);
        }
    }

    pub(super) fn clear_html_artifacts(&mut self) {
        let keys: Vec<_> = self.html_artifacts.keys().cloned().collect();
        for (target, surface) in keys {
            if let Some((list, index)) = self.artifact_row_index(&target, surface) {
                list.remeasure_items(index..index + 1);
            }
        }
        self.html_artifacts.clear();
    }

    pub(super) fn clear_html_artifacts_on(&mut self, environment: &str) {
        let keys: Vec<_> = self
            .html_artifacts
            .keys()
            .filter(|(target, _)| target.environment == environment)
            .cloned()
            .collect();
        for (target, surface) in &keys {
            if let Some((list, index)) = self.artifact_row_index(target, *surface) {
                list.remeasure_items(index..index + 1);
            }
        }
        self.html_artifacts
            .retain(|(target, _), _| target.environment != environment);
    }

    pub(super) fn html_artifact_element(
        &mut self,
        entry: &Entry,
        reference: &Reference,
        surface: TranscriptSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = self.artifact_target(entry, reference, surface)?;
        if !self.can_view_html_source(&target.environment) {
            return None;
        }
        self.ensure_html_artifact(&target, surface, cx);
        let preview = self.html_artifacts.get_mut(&(target, surface))?;
        let native = Self::native_artifact(preview, window, cx);
        if native.is_none() && matches!(preview.view, View::Ready { .. }) {
            preview.view = View::Failed;
            return None;
        }
        let native = native?;
        let lane = match self.html_preview_width {
            settings_appearance::HtmlPreviewWidth::Chat => {
                settings_appearance::HtmlPreviewWidth::Chat
                    .resolve(CHAT_CONTENT_WIDTH, f32::INFINITY)
            }
            settings_appearance::HtmlPreviewWidth::Wide => {
                settings_appearance::HtmlPreviewWidth::Wide
                    .resolve(CHAT_CONTENT_WIDTH, f32::INFINITY)
            }
            settings_appearance::HtmlPreviewWidth::Full => (self.main_width.get() - 48.).max(0.),
        };
        let height = reference.frame_height(lane.max(1.));
        Some(
            div()
                .w_full()
                .h(px(height))
                .child(native)
                .into_any_element(),
        )
    }

    #[cfg(target_os = "macos")]
    fn native_artifact(
        preview: &mut Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::NativeView> {
        let View::Ready { artifact, native } = &mut preview.view else {
            return None;
        };
        if native.is_none() {
            // SAFETY: rendering runs on the main thread and `window` owns the native view host.
            *native = unsafe { crate::html_artifact::ArtifactWebView::new(artifact, window, cx) };
        }
        native.as_ref().map(|view| view.native.clone())
    }

    #[cfg(not(target_os = "macos"))]
    fn native_artifact(
        _preview: &mut Preview,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::NativeView> {
        None
    }
}
