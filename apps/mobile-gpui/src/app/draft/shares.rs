use super::*;
use crate::net::uploads::{self, Picked};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
pub(in crate::app) struct Inbox {
    pending: Vec<Share>,
    choosing: bool,
    error: Option<&'static str>,
}

#[derive(Clone, serde::Deserialize)]
struct Item {
    name: String,
    mime: String,
}
#[derive(Clone, serde::Deserialize)]
struct Share {
    #[serde(skip)]
    source: PathBuf,
    text: String,
    files: Vec<Item>,
    #[serde(skip)]
    group: bool,
}

#[cfg(target_os = "ios")]
fn native_string(raw: *mut libc::c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    unsafe {
        let s = std::ffi::CStr::from_ptr(raw)
            .to_str()
            .ok()
            .map(String::from);
        libc::free(raw.cast());
        s
    }
}

#[cfg(any(target_os = "ios", test))]
fn mime(path: &Path) -> String {
    #[cfg(target_os = "ios")]
    {
        unsafe extern "C" {
            fn t3_share_type(ext: *const libc::c_char) -> *mut libc::c_char;
        }
        if let Some(ext) = path
            .extension()
            .and_then(|s| s.to_str())
            .and_then(|s| std::ffi::CString::new(s).ok())
            && let Some(mime) = native_string(unsafe { t3_share_type(ext.as_ptr()) })
        {
            return mime;
        }
    }
    let _ = path;
    "application/octet-stream".into()
}

#[cfg(any(target_os = "ios", test))]
fn scan(documents: &Path, group: Option<&Path>) -> Vec<Share> {
    let mut entries = Vec::new();
    for file in fs::read_dir(documents).into_iter().flatten().flatten() {
        if !file.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let name = file.file_name().to_string_lossy().into_owned();
        entries.push(Share {
            source: file.path(),
            text: String::new(),
            files: vec![Item {
                name,
                mime: mime(&file.path()),
            }],
            group: false,
        });
    }
    if let Some(group) = group {
        for file in fs::read_dir(group).into_iter().flatten().flatten() {
            if !file.file_type().is_ok_and(|t| t.is_dir())
                || !file.file_name().to_string_lossy().starts_with("ready-")
            {
                continue;
            }
            let manifest = file.path().join("share.json");
            if !fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file() && m.len() <= 1024 * 1024)
            {
                continue;
            }
            let Some(mut share) = fs::read(manifest)
                .ok()
                .and_then(|b| serde_json::from_slice::<Share>(&b).ok())
            else {
                continue;
            };
            if share.files.len() > 8
                || share.text.encode_utf16().count() > 120_000
                || (share.files.is_empty() && share.text.trim().is_empty())
            {
                continue;
            }
            share.source = file.path();
            share.group = true;
            entries.push(share);
        }
    }
    entries.sort_by_cached_key(|s| {
        std::cmp::Reverse(fs::metadata(&s.source).and_then(|m| m.modified()).ok())
    });
    entries
}

impl Share {
    fn prepare(&self, limit: u64) -> Result<uploads::Files, &'static str> {
        let mut files = vec![];
        for (i, item) in self.files.iter().enumerate() {
            let path = if self.group {
                self.source.join(i.to_string())
            } else {
                self.source.clone()
            };
            let failure = "One shared file could not be read.";
            let meta = fs::symlink_metadata(&path).map_err(|_| failure)?;
            if !meta.is_file() || item.name.contains(['/', '\\', '\0']) {
                return Err(failure);
            }
            let temp = std::env::temp_dir().join(crate::compose::new_id().map_err(|_| failure)?);
            if meta.len() > 50 * 1024 * 1024 {
                return Err("File exceeds the upload limit.");
            }
            if fs::hard_link(&path, &temp).is_err() {
                // An App Group and the main app can occupy different containers.
                if fs::copy(&path, &temp).is_err() {
                    let _ = fs::remove_file(&temp);
                    return Err(failure);
                }
            }
            files.push(Arc::new(Picked {
                path: temp,
                name: item.name.clone(),
                mime: item.mime.clone(),
                size: meta.len(),
                is_pasted_text: false,
                reference: None,
            }));
        }
        uploads::validate(&files, limit)?;
        Ok(files)
    }

    fn consume(&self) -> std::io::Result<()> {
        if self.group {
            fs::remove_dir_all(&self.source)
        } else {
            fs::remove_file(&self.source)
        }
    }
}

impl App {
    pub(crate) fn refresh_shares(&mut self, cx: &mut Context<Self>) {
        #[cfg(all(target_os = "ios", not(test)))]
        {
            unsafe extern "C" {
                fn t3_share_group() -> *mut libc::c_char;
            }
            let Some(home) = std::env::var_os("HOME") else {
                return;
            };
            let group =
                native_string(unsafe { t3_share_group() }).map(|p| PathBuf::from(p).join("Shares"));
            self.incoming.pending = scan(
                &PathBuf::from(home).join("Documents/Inbox"),
                group.as_deref(),
            );
            cx.notify();
        }
        #[cfg(any(not(target_os = "ios"), test))]
        let _ = cx;
    }

    fn import_shared(
        &mut self,
        source: &Path,
        owner: Owner,
        project: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(share) = self
            .incoming
            .pending
            .first()
            .filter(|s| s.source == source)
            .cloned()
        else {
            return;
        };
        let Some(env) = self.environments.iter().find(|e| {
            e.id == owner
                && e.session_saved
                && e.status == Status::Connected
                && e.access.operate
                && e.access.read
                && e.projects.iter().any(|p| p.id == project)
        }) else {
            return;
        };
        let Some(info) = env.info.as_ref() else {
            return;
        };
        if self.pending.is_some() {
            return;
        }
        let files = match share.prepare(info.file_limit) {
            Ok(files) => files,
            Err(reason) => {
                self.incoming.error = Some(reason);
                cx.notify();
                return;
            }
        };
        if !self.begin_fresh_thread(owner, project.to_owned(), cx) {
            return;
        }
        self.input
            .update(cx, |field, cx| field.reset(&share.text, cx));
        self.draft.attachments = files;
        self.load_thumbnails(0, cx);
        if self.save_draft_checked(cx) {
            if share.consume().is_ok() {
                self.incoming.pending.remove(0);
            } else {
                self.send_error = Some("The shared content could not be saved.".into());
            }
            self.sync_draft_uploads();
        }
        self.incoming.choosing = false;
        self.incoming.error = None;
        cx.notify();
    }

    pub(in crate::app) fn share_banner(&self, cx: &Context<Self>) -> Option<Div> {
        let share = self.incoming.pending.first()?;
        let source = share.source.clone();
        let p = self.settings.prefs.appearance.palette();
        let title = share
            .files
            .first()
            .map(|f| f.name.clone())
            .unwrap_or_else(|| share.text.chars().take(80).collect());
        let mut panel = column()
            .mx_3()
            .mb_2()
            .rounded(px(16.))
            .bg(rgb(p.panel))
            .max_h(px(280.));
        let choose = self.local("Choose project");
        panel = panel.child(
            row()
                .child(
                    controls::row_button("incoming-share", choose.clone().into())
                        .flex_1()
                        .min_w_0()
                        .child(Icon::Projects.sized_symbol("square.and.arrow.down", 18., p.accent))
                        .child(
                            column()
                                .flex_1()
                                .child(div().truncate().child(title))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(rgb(p.accent))
                                        .child(choose),
                                ),
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.incoming.choosing = !app.incoming.choosing;
                            cx.notify();
                        })),
                )
                .child(
                    button("discard-share", self.local("Discard"))
                        .w(px(44.))
                        .child(Icon::Close.sized_symbol("xmark", 15., p.muted))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(share) =
                                app.incoming.pending.first().filter(|s| s.source == source)
                                && share.consume().is_ok()
                            {
                                app.incoming.pending.remove(0);
                                app.incoming.choosing = false;
                                app.incoming.error = None;
                                cx.notify();
                            }
                        })),
                ),
        );
        if let Some(error) = self.incoming.error {
            panel = panel.child(
                div()
                    .px_3()
                    .text_color(rgb(p.danger))
                    .child(self.local(error)),
            );
        }
        if self.incoming.choosing {
            let mut projects = column().id("share-projects").min_h_0().overflow_y_scroll();
            for env in self.environments.iter().filter(|e| {
                e.session_saved
                    && e.access.operate
                    && e.access.read
                    && e.info.is_some()
                    && e.status == Status::Connected
            }) {
                let owner = env.id;
                projects = projects.child(
                    div()
                        .px_3()
                        .text_color(rgb(p.muted))
                        .child(machine_name(env)),
                );
                for pr in env.projects.iter().filter(|p| p.auto_selectable) {
                    let id = pr.id.clone();
                    let source = share.source.clone();
                    projects = projects.child(
                        controls::row_button(
                            format!("share-{owner}-{id}"),
                            pr.title.clone().into(),
                        )
                        .child(div().truncate().child(pr.title.clone()))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.import_shared(&source, owner, &id, cx)
                        })),
                    );
                }
            }
            panel = panel.child(projects);
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    fn share_picker_preserves_the_existing_draft_and_does_not_launch(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::app::tests::{draw, tap};
        use crate::outbox::Slot;
        use serde_json::json;
        let base = format!("outbox-test:{}", crate::compose::new_id().unwrap());
        let dir = std::env::temp_dir().join(crate::compose::new_id().unwrap());
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("item.txt"), b"local").unwrap();
        let (commands, requests) = async_channel::unbounded();
        let (view,cx)=cx.add_window_view(|window,cx|{
            window.resize(gpui::size(px(390.),px(844.)));
            let mut app=App::new(commands,window,cx);
            let mut env=Environment::new(1,base.clone());
            env.status=Status::Connected;
            env.access=Access{read:true,operate:true,epoch:1,..Default::default()};
            let mut shell=crate::shell_model::Shell::default();
            shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project","workspaceRoot":"/p"}],"threads":[]}}));
            env.projects=shell.projects();
            let config=json!({"environment":{"environmentId":"env","capabilities":{"fileAttachments":{"maxUploadBytes":52428800}}},"providers":[{"instanceId":"example","enabled":true,"status":"ready","models":[{"slug":"example"}]}]});
            env.info=Some(Box::new(crate::environment_settings::Info::decode(&config)));
            env.models=crate::compose::models(&config);
            app.environments.push(env);
            app.screen=Screen::List;
            app.incoming.pending=scan(&dir,None);
            app
        });
        let old = Slot::for_project(&base, "env", "p", "/p")
            .unwrap()
            .fresh()
            .unwrap();
        old.save(
            crate::outbox::Snapshot {
                text: "existing".into(),
                model: None,
                options: Default::default(),
                files: vec![],
            },
            false,
        )
        .unwrap();
        draw(cx);
        tap(cx, "incoming-share");
        tap(cx, "share-1-p");
        view.update(cx, |app, _| {
            assert!(app.incoming.pending.is_empty());
            assert_eq!(app.draft.attachments.len(), 1);
            assert_eq!(fs::read(&app.draft.attachments[0].path).unwrap(), b"local");
        });
        assert_eq!(old.restore().unwrap().unwrap().draft.text, "existing");
        assert_eq!(Slot::list(&base).unwrap().len(), 2);
        while let Ok((_, request)) = requests.try_recv() {
            assert!(!matches!(request, Command::Send { .. }));
        }
        Slot::forget(&base);
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn import_preserves_the_source_until_consumed_and_rejects_symlinks() {
        let dir = std::env::temp_dir().join(crate::compose::new_id().unwrap());
        fs::create_dir(&dir).unwrap();
        let source = dir.join("sample.txt");
        fs::write(&source, b"sample").unwrap();
        let group = dir.join("ready-1");
        fs::create_dir(&group).unwrap();
        fs::write(
            group.join("share.json"),
            r#"{"text":"note","files":[{"name":"item.txt","mime":"text/plain"}]}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(&source, group.join("0")).unwrap();
        let shares = scan(&dir, Some(&dir));
        assert_eq!(shares.len(), 2);
        let doc = shares.iter().find(|s| !s.group).unwrap();
        assert!(doc.prepare(0).is_err());
        assert!(source.exists());
        let bundle = shares.iter().find(|s| s.group).unwrap();
        assert!(bundle.prepare(32).is_err());
        fs::remove_file(group.join("0")).unwrap();
        fs::write(group.join("0"), b"shared").unwrap();
        let imported = bundle.prepare(32).unwrap();
        bundle.consume().unwrap();
        assert_eq!(fs::read(&imported[0].path).unwrap(), b"shared");
        let files = doc.prepare(32).unwrap();
        doc.consume().unwrap();
        assert_eq!(fs::read(&files[0].path).unwrap(), b"sample");
        fs::remove_dir_all(dir).unwrap();
    }
}
