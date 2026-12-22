use super::*;
use crate::net::uploads::{self, Picked, Status as UploadStatus};
use std::sync::Arc;

impl App {
    pub(super) fn sync_draft_uploads(&mut self) {
        self.draft.uploads.retain(|(f, _)| {
            self.draft
                .attachments
                .iter()
                .any(|file| Arc::ptr_eq(f, file))
        });
        self.request_uploads(None);
    }

    fn request_uploads(&self, retry: Option<Arc<Picked>>) {
        let Some((env, project)) = self
            .composer_env()
            .filter(|(e, _)| e.status == Status::Connected && e.access.read && e.access.operate)
        else {
            return;
        };
        let _ = self.commands.try_send((
            env.id,
            Command::DraftUploads(uploads::Sync {
                epoch: env.access.epoch,
                project: project.id.clone(),
                files: self.draft.attachments.clone(),
                retry,
            }),
        ));
    }

    pub(super) fn discard_draft_uploads(&mut self) {
        if !self.draft.attachments.is_empty() {
            self.draft.attachments.clear();
            self.sync_draft_uploads();
        }
    }

    pub(super) fn upload_changed(&mut self, change: uploads::Change) {
        if !self
            .draft
            .attachments
            .iter()
            .any(|f| Arc::ptr_eq(f, &change.file))
        {
            return;
        }
        if let Some((_, state)) = self
            .draft
            .uploads
            .iter_mut()
            .find(|(f, _)| Arc::ptr_eq(f, &change.file))
        {
            *state = change.status;
        } else {
            self.draft.uploads.push((change.file, change.status));
        }
    }

    pub(super) fn has_failed_upload(&self) -> bool {
        self.draft
            .uploads
            .iter()
            .any(|(_, status)| *status == UploadStatus::Failed)
    }

    pub(super) fn draft_uploading(&self) -> bool {
        self.draft
            .attachments
            .iter()
            .any(|file| self.upload_status(file) != UploadStatus::Ready)
    }

    fn upload_status(&self, file: &Arc<Picked>) -> UploadStatus {
        self.draft
            .uploads
            .iter()
            .find(|(f, _)| Arc::ptr_eq(f, file))
            .map_or(UploadStatus::Uploading(0), |(_, status)| *status)
    }

    pub(super) fn upload_indicator(
        &self,
        index: usize,
        file: &Arc<Picked>,
        cx: &Context<Self>,
    ) -> gpui::Div {
        let p = self.settings.prefs.appearance.palette();
        let field = div()
            .flex_none()
            .text_size(px(12.))
            .text_color(rgb(p.muted));
        match self.upload_status(file) {
            UploadStatus::Ready => field.child(crate::icons::checkmark(p.accent)),
            UploadStatus::Uploading(percent) => field.child(format!("{percent}%")),
            UploadStatus::Failed => {
                let picked = file.clone();
                let id = format!("retry-attachment-{index}");
                field.child(
                    div()
                        .id(id.clone())
                        .debug_selector(move || id)
                        .role(gpui::Role::Button)
                        .aria_label(
                            self.local("Retry uploading {name}")
                                .replace("{name}", &file.name),
                        )
                        .min_w(px(44.))
                        .h(px(44.))
                        .flex()
                        .items_center()
                        .text_color(rgb(p.danger))
                        .child(self.local("Retry"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if app.pending.is_none()
                                && app.upload_status(&picked) == UploadStatus::Failed
                            {
                                app.send_error = None;
                                app.request_uploads(Some(picked.clone()));
                                cx.notify();
                            }
                        })),
                )
            }
        }
    }
}
