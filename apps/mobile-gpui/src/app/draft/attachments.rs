use super::*;
use crate::composer_context as context;
use crate::net::uploads::{self, Picked};
use gpui::EntityInputHandler;
use std::sync::Arc;

#[cfg(all(target_os = "ios", not(test)))]
pub(in crate::app) mod media {
    use super::*;
    use std::{
        ffi::{CString, c_char, c_void},
        os::unix::ffi::OsStrExt,
    };
    unsafe extern "C" {
        fn t3_attachment_preview(
            host: *mut c_void,
            path: *const c_char,
            name: *const c_char,
            failure: *const c_char,
            context: *mut c_void,
            closed: Option<extern "C" fn(*mut c_void)>,
        ) -> bool;
        fn t3_attachment_share(host: *mut c_void, path: *const c_char, name: *const c_char)
        -> bool;
        fn t3_attachment_thumbnail(
            path: *const c_char,
            video: bool,
            longest: f32,
            context: *mut c_void,
            send: extern "C" fn(*mut c_void, *const u8, usize),
        );
    }
    /// With `closed`, it opens only what the viewer can show and drops the sender when it closes.
    pub(in crate::app) fn preview(
        window: &Window,
        file: &Picked,
        failure: &str,
        closed: Option<async_channel::Sender<()>>,
    ) -> bool {
        extern "C" fn close(context: *mut c_void) {
            drop(unsafe { Box::from_raw(context.cast::<async_channel::Sender<()>>()) });
        }
        let (Some(host), Ok(path), Ok(name), Ok(failure)) = (
            glass::native::host(window),
            CString::new(file.path.as_os_str().as_bytes()),
            CString::new(file.name.as_str()),
            CString::new(failure),
        ) else {
            return false;
        };
        let (path, name, failure) = (path.as_ptr(), name.as_ptr(), failure.as_ptr());
        let Some(closed) = closed else {
            let none = std::ptr::null_mut();
            return unsafe { t3_attachment_preview(host, path, name, failure, none, None) };
        };
        let context = Box::into_raw(Box::new(closed)).cast();
        let shown =
            unsafe { t3_attachment_preview(host, path, name, failure, context, Some(close)) };
        if !shown {
            close(context);
        }
        shown
    }
    pub(in crate::app) fn share(window: &Window, file: &Picked) -> bool {
        let (Some(host), Ok(path), Ok(name)) = (
            glass::native::host(window),
            CString::new(file.path.as_os_str().as_bytes()),
            CString::new(file.name.as_str()),
        ) else {
            return false;
        };
        unsafe { t3_attachment_share(host, path.as_ptr(), name.as_ptr()) }
    }
    /// A preview whose longest side has at most `longest` pixels.
    pub(in crate::app) async fn thumbnail(file: &Picked, longest: f32) -> Option<gpui::Image> {
        extern "C" fn send(ctx: *mut c_void, bytes: *const u8, len: usize) {
            let tx = unsafe { Box::from_raw(ctx.cast::<async_channel::Sender<Vec<u8>>>()) };
            if !bytes.is_null() && len > 0 {
                let _ = tx.try_send(unsafe { std::slice::from_raw_parts(bytes, len) }.to_vec());
            }
        }
        let path = CString::new(file.path.as_os_str().as_bytes()).ok()?;
        let (tx, rx) = async_channel::bounded::<Vec<u8>>(1);
        unsafe {
            t3_attachment_thumbnail(
                path.as_ptr(),
                file.mime.starts_with("video/"),
                longest,
                Box::into_raw(Box::new(tx)).cast(),
                send,
            )
        }
        Some(gpui::Image::from_bytes(
            gpui::ImageFormat::PNG,
            rx.recv().await.ok()?,
        ))
    }
}

#[cfg(any(not(target_os = "ios"), test))]
pub(in crate::app) mod media {
    use super::*;
    pub(in crate::app) fn preview(
        _: &Window,
        _: &Picked,
        _: &str,
        _: Option<async_channel::Sender<()>>,
    ) -> bool {
        false
    }
    pub(in crate::app) fn share(_: &Window, _: &Picked) -> bool {
        false
    }
    pub(in crate::app) async fn thumbnail(file: &Picked, _: f32) -> Option<gpui::Image> {
        let bytes = std::fs::read(&file.path).ok()?;
        (file.mime == "image/png").then(|| gpui::Image::from_bytes(gpui::ImageFormat::PNG, bytes))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(in crate::app) enum Source {
    Camera,
    Library,
    Documents,
    Paste,
    PlainText,
}

const TOO_LARGE: &str = "File exceeds the upload limit.";

#[derive(Default)]
pub(in crate::app) struct Selection {
    fragment: Option<String>,
    records: Vec<serde_json::Value>,
    files: Vec<Picked>,
    text: Option<String>,
    error: Option<&'static str>,
    lost: bool,
    skipped: Vec<String>,
}

fn paste_name(files: &uploads::Files) -> String {
    let mut name = "pasted-text.txt".to_owned();
    let mut n = 2;
    while files
        .iter()
        .any(|file| file.name.eq_ignore_ascii_case(&name))
    {
        name = format!("pasted-text-{n}.txt");
        n += 1;
    }
    name
}

pub(in crate::app) fn append(
    files: &mut uploads::Files,
    selection: Selection,
    limit: u64,
) -> Option<&'static str> {
    let mut error = selection.error;
    for mut file in selection.files {
        if file.is_pasted_text {
            file.name = paste_name(files);
        }
        files.push(Arc::new(file));
        if let Err(e) = uploads::validate(files, limit) {
            files.pop();
            error = Some(e);
        }
    }
    error
}

#[cfg(all(target_os = "ios", not(test)))]
pub(in crate::app) use native_picker::{pasted_images, picker};

#[cfg(all(target_os = "ios", not(test)))]
mod native_picker {
    use super::*;
    use std::ffi::{CStr, c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    struct Pending {
        tx: async_channel::Sender<Selection>,
        selection: Selection,
    }
    unsafe extern "C" {
        fn t3_pasted_images() -> usize;
        fn t3_pick_attachment(
            host: *mut c_void,
            source: Source,
            slots: usize,
            limit: u64,
            available: usize,
            context: *mut c_void,
            emit: extern "C" fn(*mut c_void, u8, *const c_char, *const c_char, *const c_char, u64),
        );
    }
    extern "C" fn emit(
        context: *mut c_void,
        kind: u8,
        path: *const c_char,
        name: *const c_char,
        mime: *const c_char,
        size: u64,
    ) {
        // The delegate serializes each batch. Only the final completion (including
        // cancellation or partial failure) releases the context and publishes the batch.
        let context = context.cast::<Pending>();
        if kind == 1 || kind == 2 {
            let picked = unsafe {
                Picked {
                    reference: None,
                    path: std::ffi::OsStr::from_bytes(CStr::from_ptr(path).to_bytes()).into(),
                    name: CStr::from_ptr(name).to_string_lossy().trim().to_owned(),
                    mime: CStr::from_ptr(mime).to_string_lossy().into_owned(),
                    size,
                    is_pasted_text: kind == 2,
                }
            };
            unsafe {
                (*context).selection.files.push(picked);
            }
            return;
        }
        if kind == 10 {
            let bytes = unsafe { std::slice::from_raw_parts(path.cast::<u8>(), size as usize) };
            unsafe {
                (*context).selection.fragment = std::str::from_utf8(bytes)
                    .ok()
                    .filter(|s| s.encode_utf16().count() <= 16_000_000)
                    .map(str::to_owned);
            }
            return;
        }
        if kind == 3 {
            let bytes = unsafe { std::slice::from_raw_parts(path.cast::<u8>(), size as usize) };
            unsafe {
                (*context).selection.text = Some(String::from_utf8_lossy(bytes).into_owned());
            }
            return;
        }
        let Pending { tx, mut selection } = *unsafe { Box::from_raw(context) };
        selection.error = match kind {
            0 => None,
            5 => Some(TOO_LARGE),
            6 => Some("Too many attachments"),
            7 => Some("Could not open the camera."),
            8 => Some("Camera access was denied for this app. Open Settings to enable it."),
            9 => Some("Clipboard is empty."),
            _ => Some("Could not attach file"),
        };
        let _ = tx.try_send(selection);
    }

    type Drops = async_channel::Sender<async_channel::Receiver<Selection>>;
    struct Target {
        handle: *mut c_void,
        _drops: Box<Drops>,
    }
    unsafe extern "C" {
        fn t3_image_drop_create(
            host: *mut c_void,
            sender: *mut c_void,
            begin: extern "C" fn(*mut c_void) -> *mut c_void,
            emit: extern "C" fn(*mut c_void, u8, *const c_char, *const c_char, *const c_char, u64),
        ) -> *mut c_void;
        fn t3_image_drop_update(handle: *mut c_void, bounds: *const f32, slots: usize);
        fn t3_image_drop_release(handle: *mut c_void);
    }
    impl Drop for Target {
        fn drop(&mut self) {
            unsafe { t3_image_drop_release(self.handle) }
        }
    }

    extern "C" fn begin(sender: *mut c_void) -> *mut c_void {
        // The main-thread drop delegate borrows the sender until Target::drop.
        let drops = unsafe { &*sender.cast::<Drops>() };
        let (tx, rx) = async_channel::bounded(1);
        if drops.try_send(rx).is_err() {
            return std::ptr::null_mut();
        }
        Box::into_raw(Box::new(Pending {
            tx,
            selection: Selection::default(),
        }))
        .cast()
    }

    impl App {
        pub(in crate::app::draft) fn drop_target(
            &self,
            cx: &Context<Self>,
        ) -> Option<impl IntoElement + use<>> {
            let (env, project) = self.composer_env()?;
            if env.status != Status::Connected
                || !env.access.read
                || !env.access.operate
                || self.pending.is_some()
                || self.draft.picking
                || self.draft.menu.is_some()
                || self.draft.paste_menu
            {
                return None;
            }
            let slots = 100usize.saturating_sub(self.draft.attachments.len());
            let (owner, epoch, project, generation) = (
                env.id,
                env.access.epoch,
                project.id.clone(),
                self.draft.generation,
            );
            let app = cx.weak_entity();
            Some(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let Some(host) = glass::native::host(window) else {
                            return;
                        };
                        let bounds = bounds.intersect(&window.content_mask().bounds);
                        let id = format!("image-drop-{owner}-{epoch}-{generation}-{project}");
                        let target = window.use_keyed_state(id, cx, |window, cx| {
                            let (tx, rx) = async_channel::bounded(1);
                            let mut drops = Box::new(tx);
                            let handle = unsafe {
                                t3_image_drop_create(
                                    host,
                                    std::ptr::from_mut(&mut *drops).cast(),
                                    begin,
                                    emit,
                                )
                            };
                            window
                                .spawn(cx, async move |cx| {
                                    while let Ok(selection) = rx.recv().await {
                                        if app
                                            .update_in(cx, |app, window, cx| {
                                                if app.current_request(
                                                    owner, epoch, &project, generation,
                                                ) && app.draft.menu.is_none()
                                                    && !app.draft.paste_menu
                                                {
                                                    app.receive_attachment(
                                                        Source::Library,
                                                        Some(selection),
                                                        window,
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }
                                            })
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                })
                                .detach();
                            Target {
                                handle,
                                _drops: drops,
                            }
                        });
                        let rect = [
                            bounds.left(),
                            bounds.top(),
                            bounds.size.width,
                            bounds.size.height,
                        ]
                        .map(f32::from);
                        unsafe {
                            t3_image_drop_update(target.read(cx).handle, rect.as_ptr(), slots)
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        }
    }

    pub(in crate::app) fn pasted_images() -> usize {
        unsafe { t3_pasted_images() }
    }

    pub(in crate::app) fn picker(
        window: &Window,
        source: Source,
        slots: usize,
        limit: u64,
        available: usize,
    ) -> async_channel::Receiver<Selection> {
        let (tx, rx) = async_channel::bounded(1);
        if let Some(host) = glass::native::host(window) {
            let pending = Pending {
                tx,
                selection: Selection::default(),
            };
            unsafe {
                t3_pick_attachment(
                    host,
                    source,
                    slots,
                    limit,
                    available,
                    Box::into_raw(Box::new(pending)).cast(),
                    emit,
                )
            }
        }
        rx
    }
}
#[cfg(any(not(target_os = "ios"), test))]
fn pasted_images() -> usize {
    0
}
#[cfg(any(not(target_os = "ios"), test))]
pub(in crate::app) fn picker(
    _: &Window,
    source: Source,
    _: usize,
    _: u64,
    _: usize,
) -> async_channel::Receiver<Selection> {
    let (tx, rx) = async_channel::bounded(1);
    #[cfg(test)]
    if matches!(source, Source::Paste | Source::PlainText)
        && let Some((text, fragment)) = super::clipboard::last_copy()
    {
        let _ = tx.try_send(Selection {
            text: Some(text),
            fragment: if source == Source::Paste {
                fragment
            } else {
                None
            },
            ..Default::default()
        });
    }
    let _ = (source, tx);
    rx
}

impl App {
    pub(super) fn preview_reference(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut files = self.draft.attachments.iter();
        let Some(file) = files.find(|file| file.reference.as_deref() == Some(id)) else {
            return false;
        };
        let file = file.clone();
        self.preview_picked(&file, window, cx);
        true
    }
    pub(in crate::app) fn pick_attachment(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.receive_attachment(source, None, window, cx);
    }

    /// Files of any type can go into the message.
    pub(in crate::app) fn takes_files(&self) -> bool {
        self.composer_env().is_some_and(|(env, _)| {
            env.info.as_ref().is_some_and(|info| info.file_limit > 0)
                && env.access.operate
                && env.access.read
        })
    }

    /// Adds a copy of a file on the phone to the message.
    pub(in crate::app) fn attach_copy(
        &mut self,
        file: &Picked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.draft.attachments.len() >= 100 {
            return Err("This message already has as many attachments as it can hold.");
        }
        let limit = self
            .composer_env()
            .filter(|(env, _)| env.status == Status::Connected)
            .and_then(|(env, _)| Some(env.info.as_ref()?.file_limit))
            .ok_or("")?;
        let path = std::env::temp_dir().join(crate::compose::new_id().map_err(|_| "")?);
        std::fs::copy(&file.path, &path).map_err(|_| "")?;
        let files = vec![Arc::new(Picked {
            reference: None,
            name: file.name.clone(),
            mime: file.mime.clone(),
            path,
            size: file.size,
            is_pasted_text: false,
        })];
        uploads::validate(&files, limit)?;
        let (sender, selection) = async_channel::bounded(1);
        let files = files.into_iter().filter_map(Arc::into_inner).collect();
        let sent = sender.try_send(Selection {
            files,
            ..Default::default()
        });
        sent.map_err(|_| "")?;
        self.receive_attachment(Source::Documents, Some(selection), window, cx);
        Ok(())
    }

    fn receive_attachment(
        &mut self,
        source: Source,
        dropped: Option<async_channel::Receiver<Selection>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((env, p)) = self.composer_env() else {
            return;
        };
        let limit = env.info.as_ref().map_or(0, |info| info.file_limit);
        if self.pending.is_some()
            || self.draft.picking
            || self.draft_voice.is_some()
            || !env.access.operate
            || !env.access.read
            || env.status != Status::Connected
            || (source == Source::Documents && limit == 0)
        {
            return;
        }
        let (owner, epoch, project, generation) = (
            env.id,
            env.access.epoch,
            p.id.clone(),
            self.draft.generation,
        );
        let environment = env
            .info
            .as_ref()
            .and_then(|info| info.environment_id.clone());
        self.draft.menu = None;
        self.send_error = None;
        self.draft.picking = true;
        let available = 120_000usize.saturating_sub(self.input.read(cx).unselected_utf16_len());
        let slots = 100usize.saturating_sub(self.draft.attachments.len());
        let origins: Vec<_> = self
            .environments
            .iter()
            .filter(|env| env.status == Status::Connected && env.access.read)
            .filter_map(|env| {
                Some((
                    env.info.as_ref()?.environment_id.clone()?,
                    env.id,
                    env.access.epoch,
                ))
            })
            .collect();
        let commands = self.commands.clone();
        if source == Source::Paste {
            self.draft.pasting = pasted_images().min(slots);
        }
        let rx = dropped.unwrap_or_else(|| picker(window, source, slots, limit, available));
        cx.spawn_in(window, async move |this, cx| {
            let mut selection = rx.recv().await.unwrap_or_else(|_| Selection {
                error: Some("Could not attach file"),
                ..Default::default()
            });
            if source == Source::Paste
                && let Some(text) = selection.text.take()
            {
                if selection.fragment.is_some() || context::contains_threads(&text) {
                    let _ = this.update(cx, |app, cx| {
                        if generation == app.draft.generation {
                            app.draft.importing = true;
                            cx.notify();
                        }
                    });
                }
                let mut peers = std::collections::HashSet::new();
                if context::contains_threads(&text) {
                    let (reply, names) = async_channel::bounded(1);
                    if commands
                        .try_send((owner, Command::ThreadPeers { epoch, reply }))
                        .is_ok()
                    {
                        peers = names.recv().await.unwrap_or_default();
                    }
                }
                let Ok(imported) = this.update(cx, |app, _| {
                    context::import(
                        &text,
                        selection.fragment.as_deref(),
                        environment.as_deref(),
                        &peers,
                        |machine, id| {
                            app.environments
                                .iter()
                                .filter(|e| {
                                    e.status == Status::Connected
                                        && e.access.read
                                        && e.info.as_ref().and_then(|i| i.environment_id.as_deref())
                                            == Some(machine)
                                })
                                .find_map(|e| {
                                    e.rows.iter().find(|r| r.id == id).map(|r| r.title.clone())
                                })
                        },
                    )
                }) else {
                    return;
                };
                match imported {
                    Err(e) => selection.error = Some(e),
                    Ok(import) => {
                        selection.text = Some(import.text);
                        selection.records = import.records;
                        selection.lost = import.lost;
                        selection.skipped = import.skipped;
                        for record in import.files {
                            match super::clipboard::local(&record) {
                                Ok(Some(file)) if selection.files.len() < slots => {
                                    selection.files.push(file);
                                    continue;
                                }
                                Ok(Some(_)) | Err(()) => {
                                    selection.lost = true;
                                    continue;
                                }
                                Ok(None) => {}
                            }
                            let Some((_, origin, epoch)) = origins
                                .iter()
                                .find(|(env, _, _)| record["environmentId"] == env.as_str())
                            else {
                                selection.lost = true;
                                continue;
                            };
                            let (reply, rx) = async_channel::bounded(1);
                            let request = crate::net::context_file::Request {
                                epoch: *epoch,
                                record,
                                reply,
                            };
                            if selection.files.len() < slots
                                && commands
                                    .try_send((*origin, Command::ContextFile(Box::new(request))))
                                    .is_ok()
                                && let Ok(file) = rx.recv().await
                            {
                                selection.files.push(file);
                            } else {
                                selection.lost = true;
                            }
                        }
                    }
                }
            }
            let _ = this.update_in(cx, |app, window, cx| {
                if generation != app.draft.generation {
                    return;
                }
                app.draft.picking = false;
                app.draft.pasting = 0;
                app.draft.importing = false;
                cx.notify();
                if app.pending.is_some() || !app.current_request(owner, epoch, &project, generation)
                {
                    return;
                }
                let pastes = matches!(source, Source::Paste | Source::PlainText);
                match selection.error {
                    Some(TOO_LARGE) if pastes => {
                        app.alert(
                            "Pasted text is too large for this message",
                            "Remove some text or an attachment, then paste again.",
                            window,
                            cx,
                        );
                        return;
                    }
                    Some(context::NOT_PASTED) => {
                        app.alert(context::NOT_PASTED, "Try copying again.", window, cx);
                        return;
                    }
                    Some(context::NO_ROOM) => {
                        app.alert(context::NOT_PASTED, context::NO_ROOM, window, cx);
                        return;
                    }
                    _ => {}
                }
                let Some((env, _)) = app
                    .composer_env()
                    .filter(|(env, _)| env.access.operate && env.status == Status::Connected)
                else {
                    return;
                };
                let limit = env.info.as_ref().map_or(0, |info| info.file_limit);
                let mut insertion = selection.text.take().unwrap_or_default();
                let current = app.input.read(cx).text();
                let mut options = match (&app.screen, app.model.as_ref()) {
                    (Screen::New { .. }, Some(model)) => app.options(env, &project, model),
                    _ => app.draft.options.clone().unwrap_or_default(),
                };
                options.context = context::retained(&current, &options.context);
                options.context.append(&mut selection.records);
                if options.context.len() + app.draft.attachments.len() + selection.files.len() > 200
                {
                    app.alert(context::NOT_PASTED, context::NO_ROOM, window, cx);
                    return;
                }
                let has_text = !current.trim().is_empty();
                for file in &mut selection.files {
                    if file.reference.is_none() && (has_text || !file.image()) {
                        file.reference = crate::compose::new_id().ok();
                    }
                }
                let warning = app.paste_warning(selection.lost, &selection.skipped);
                let count = app.draft.attachments.len();
                let before = app.draft_frame(cx);
                app.send_error =
                    append(&mut app.draft.attachments, selection, limit).map(String::from);
                for record in &mut options.context {
                    if let Some(id) = record["screenshotContextId"].as_str()
                        && !app
                            .draft
                            .attachments
                            .iter()
                            .any(|file| file.reference.as_deref() == Some(id))
                        && let Some(obj) = record.as_object_mut()
                    {
                        obj.remove("screenshotContextId");
                    }
                }
                for file in &app.draft.attachments[count..] {
                    if let Some(id) = &file.reference
                        && !insertion.contains(&format!("/{id})"))
                        && !options
                            .context
                            .iter()
                            .any(|record| record["screenshotContextId"] == id.as_str())
                    {
                        if !insertion.is_empty() || has_text {
                            insertion.push(' ');
                        }
                        insertion.push_str(&context::link(
                            &file.name,
                            if file.image() { "image" } else { "file" },
                            id,
                        ));
                        insertion.push(' ');
                    }
                }
                if !insertion.is_empty() {
                    if insertion.encode_utf16().count() + app.input.read(cx).unselected_utf16_len()
                        > 120_000
                    {
                        app.draft.attachments.truncate(count);
                        app.alert(context::NOT_PASTED, context::NO_ROOM, window, cx);
                        return;
                    }
                    if !options.context.is_empty() {
                        app.draft.options = Some(options);
                    }
                    app.input.update(cx, |input, cx| {
                        input.grouped(|input| {
                            input.replace_text_in_range(None, &insertion, window, cx)
                        })
                    });
                }
                if !insertion.is_empty() || app.draft.attachments.len() > count {
                    app.record_draft_action(before);
                }
                if app.draft.attachments.len() > count {
                    app.sync_draft_uploads();
                    app.save_draft(cx);
                }
                if let Some(warning) = warning {
                    let title = app.local("Some context is unavailable");
                    app.alert_text(&title, &warning, window, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn paste_warning(&self, lost: bool, skipped: &[String]) -> Option<String> {
        let mut parts = Vec::new();
        if lost {
            parts.push(self.local(
                "Some attachments could not be copied. Reconnect to the source environment and copy them again.",
            ));
        }
        if !skipped.is_empty() {
            let titles: Vec<_> = skipped.iter().map(|title| format!("\"{title}\"")).collect();
            let text = self.local_count("{titles} are on another machine.", titles.len() as i64);
            parts.push(text.replace("{titles}", &titles.join(", ")));
        }
        (!parts.is_empty()).then(|| {
            parts.push(self.local("Those references are marked unavailable."));
            parts.join("\n\n")
        })
    }

    pub(in crate::app) fn prune_attachment_refs(&mut self, cx: &mut Context<Self>) {
        if self.draft.attachments.is_empty() {
            return;
        }
        let text = self.input.read(cx).text();
        let refs = context::refs(&text);
        let records = self
            .draft
            .options
            .as_ref()
            .map(|o| context::retained(&text, &o.context))
            .unwrap_or_default();
        let count = self.draft.attachments.len();
        self.draft.attachments.retain(|file| {
            file.reference.as_ref().is_none_or(|id| {
                refs.iter().any(|r| r.id == id)
                    || records
                        .iter()
                        .any(|v| v["screenshotContextId"] == id.as_str())
            })
        });
        if count != self.draft.attachments.len() {
            self.sync_draft_uploads();
        }
    }

    pub(in crate::app) fn preview_picked(
        &mut self,
        file: &Arc<Picked>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        if self.show_pictures(file, window) {
            return;
        }
        if !crate::app::media::opens_alone(&file.mime) {
            let mut own = self.draft.attachments.iter();
            let attachment = files::Attachment::Here {
                file: file.clone(),
                draft: own.any(|own| Arc::ptr_eq(own, file)),
            };
            self.open_attachment(attachment, window, cx);
            return;
        }
        let failure = self.local("Could not display file preview.");
        if !media::preview(window, file, &failure, None) {
            self.send_error = Some(failure);
            cx.notify();
        }
    }

    pub(in crate::app) fn remove_attachment(
        &mut self,
        file: &Arc<Picked>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() {
            return;
        }
        let before = self.draft_frame(cx);
        self.record_draft_action(before);
        self.draft.attachments.retain(|f| !Arc::ptr_eq(f, file));
        if let Some(id) = &file.reference {
            if let Some(options) = &mut self.draft.options {
                for record in &mut options.context {
                    if record["screenshotContextId"] == id.as_str()
                        && let Some(obj) = record.as_object_mut()
                    {
                        obj.remove("screenshotContextId");
                    }
                }
            }
            self.input.update(cx, |input, cx| {
                input.grouped(|input| input.remove_reference(id, window, cx))
            });
        }
        self.sync_draft_uploads();
        self.send_error = None;
        self.save_draft(cx);
        cx.notify();
    }
}

impl App {
    pub(in crate::app) fn pick_queue_files(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((owner, epoch, _)) = self.destination(false) else {
            return;
        };
        let limit = self
            .environments
            .iter()
            .find(|e| e.id == owner)
            .and_then(|e| e.info.as_ref())
            .map_or(0, |i| i.file_limit);
        let Some(edit) = self.queue.edit.as_mut() else {
            return;
        };
        if edit.picking || (source == Source::Documents && limit == 0) {
            return;
        }
        let original = self
            .queue
            .state
            .as_ref()
            .and_then(|s| s.rows.iter().find(|r| r.id == edit.id))
            .map_or(0, |r| {
                r.attachments.len().saturating_sub(edit.removed.len())
            });
        let slots = 100usize.saturating_sub(original + edit.files.len());
        if slots == 0 {
            self.send_error = Some(self.local("Too many attachments."));
            cx.notify();
            return;
        }
        edit.picking = true;
        let field = edit.field.entity_id();
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        let rx = picker(window, source, slots, limit, 0);
        cx.spawn(async move |this, cx| {
            let selection = rx.recv().await.ok();
            let _ = this.update(cx, |app, cx| {
                let valid = matches!(app.destination(false),Ok((id,e,_)) if id==owner && epoch==e);
                let Some(edit) = app
                    .queue
                    .edit
                    .as_mut()
                    .filter(|edit| edit.field.entity_id() == field)
                else {
                    return;
                };
                edit.picking = false;
                if valid && let Some(selection) = selection {
                    app.send_error = append(&mut edit.files, selection, limit).map(String::from);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::app) fn pick_comment_files(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok((owner, epoch, _)) = self.destination(false) else {
            return;
        };
        let env = self.environments.iter().find(|e| e.id == owner);
        let limit = env
            .and_then(|e| e.info.as_ref())
            .map_or(0, |info| info.file_limit);
        let Some(comment) = self.review.comment.as_mut().filter(|c| !c.picking) else {
            return;
        };
        let slots = 100usize.saturating_sub(comment.files.len());
        if slots == 0 {
            self.send_error = Some(self.local("Too many attachments."));
            cx.notify();
            return;
        }
        comment.picking = true;
        let field = comment.field.entity_id();
        if source != Source::Paste {
            window.dismiss_virtual_keyboard();
            window.blur(cx);
        }
        let rx = picker(window, source, slots, limit, 0);
        cx.spawn_in(window, async move |this, cx| {
            let selection = rx.recv().await.ok();
            let _ = this.update_in(cx, |app, window, cx| {
                let valid =
                    matches!(app.destination(false), Ok((id, e, _)) if id == owner && e == epoch);
                let comment = app.review.comment.as_mut();
                let Some(comment) = comment.filter(|c| c.field.entity_id() == field) else {
                    return;
                };
                comment.picking = false;
                cx.notify();
                let Some(mut selection) = selection.filter(|_| valid) else {
                    return;
                };
                if let Some(text) = selection.text.take() {
                    comment.field.update(cx, |field, cx| {
                        field.replace_text_in_range(None, &text, window, cx)
                    });
                }
                let held = comment.files.len();
                let error = append(&mut comment.files, selection, limit);
                for file in comment.files.iter_mut().skip(held) {
                    if let Some(file) = std::sync::Arc::get_mut(file) {
                        file.reference = crate::compose::new_id().ok();
                    }
                }
                match error {
                    Some(error) if source == Source::Paste => {
                        app.alert("Could not paste image", error, window, cx)
                    }
                    error => app.send_error = error.map(String::from),
                }
            });
        })
        .detach();
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn image_drop_is_one_undo_step_and_ignores_late_results(cx: &mut gpui::TestAppContext) {
        let (tx, _rx) = async_channel::unbounded();
        let (view,ref mut cx)=cx.add_window_view(|window,cx|{
            let mut app=App::new(tx,window,cx);
            let mut env=Environment::new(1,"https://example.test".into());
            env.status=Status::Connected;
            env.access=Access{read:true,operate:true,epoch:3,..Default::default()};
            let mut shell=crate::shell_model::Shell::default();
            shell.apply(&serde_json::json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project","workspaceRoot":"/project"}],"threads":[]}}));
            env.projects=shell.projects();
            app.environments.push(env);
            app.screen=Screen::New{owner:1,project:"p".into()};
            app.reset_input(cx);
            app
        });
        let selection = || Selection {
            files: ["map.gif", "photo.png"]
                .map(|name| Picked {
                    reference: None,
                    path: Default::default(),
                    name: name.into(),
                    mime: if name.ends_with(".gif") {
                        "image/gif"
                    } else {
                        "image/png"
                    }
                    .into(),
                    size: 10,
                    is_pasted_text: false,
                })
                .into(),
            ..Default::default()
        };
        let start = |app: &mut App, window: &mut Window, cx: &mut Context<App>| {
            let (send, rx) = async_channel::bounded(1);
            app.receive_attachment(Source::Library, Some(rx), window, cx);
            assert!(app.draft.picking);
            send
        };
        let first = view.update_in(cx, start);
        first.try_send(selection()).unwrap();
        cx.run_until_parked();
        view.update_in(cx, |app, window, cx| {
            assert_eq!(
                app.draft
                    .attachments
                    .iter()
                    .map(|file| file.name.as_str())
                    .collect::<Vec<_>>(),
                ["map.gif", "photo.png"]
            );
            app.undo_draft(window, cx);
            assert!(app.draft.attachments.is_empty());
        });
        let late = view.update_in(cx, start);
        view.update(cx, |app, _| app.draft.clear());
        late.try_send(selection()).unwrap();
        cx.run_until_parked();
        view.update(cx, |app, _| assert!(app.draft.attachments.is_empty()));
    }

    #[test]
    fn batch_keeps_valid_picks_in_order_and_pastes_have_distinct_names() {
        let pick = |name: &str, size, is_pasted_text| Picked {
            reference: None,
            path: Default::default(),
            name: name.to_owned(),
            mime: "text/plain;charset=utf-8".into(),
            size,
            is_pasted_text,
        };
        let mut files = vec![Arc::new(pick("PASTED-TEXT.txt", 4, false))];
        let batch = Selection {
            files: vec![
                pick("a.txt", 2, false),
                pick("large.txt", 6, false),
                pick("b.txt", 3, false),
                pick("pasted-text.txt", 1, true),
                pick("pasted-text.txt", 2, true),
            ],
            ..Default::default()
        };
        assert_eq!(
            append(&mut files, batch, 5),
            Some("File exceeds the upload limit.")
        );
        assert_eq!(
            files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            [
                "PASTED-TEXT.txt",
                "a.txt",
                "b.txt",
                "pasted-text-2.txt",
                "pasted-text-3.txt"
            ]
        );
        assert_eq!(append(&mut files, Selection::default(), 5), None);
        assert_eq!(files.len(), 5);
    }
}
