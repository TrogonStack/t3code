use super::popup::Kind;
use super::*;
use crate::{
    compose::LaunchOptions,
    icons::{self, Chevron, Icon},
    net::{branches, draft_files},
};
use gpui::{Div, Stateful};
pub(super) mod attachments;
pub(super) mod clipboard;
mod command_menu;
mod document;
mod edit_menu;
mod history;
mod inspector;
mod recovery;
pub(super) mod shares;
pub(super) mod syntax;

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Context,
    Drafts,
    Models,
    Projects,
    Branches,
    Repositories,
    Files,
    Browser,
    Git,
    Options,
}

// Keep unsent replies local to the selected conversation. Upload handles and
// in-flight UI callbacks belong to a single open editor and must never be restored.
pub(super) struct Reply {
    text: String,
    files: crate::net::uploads::Files,
    context: Vec<serde_json::Value>,
}

#[derive(Default)]
pub(super) struct Draft {
    history: history::History,
    reply_slot: Option<crate::outbox::Slot>,
    focused_context: String,
    recovery: recovery::Recovery,
    paste_menu: bool,
    pub(super) attachments: crate::net::uploads::Files,
    pub(super) picking: bool,
    /// Pasted pictures that are not attached yet.
    pub(super) pasting: usize,
    pub(super) importing: bool,
    pub(super) uploads: Vec<(
        std::sync::Arc<crate::net::uploads::Picked>,
        crate::net::uploads::Status,
    )>,
    generation: u64,
    menu: Option<Menu>,
    options: Option<LaunchOptions>,
    refs: Option<branches::Page>,
    repos: Option<branches::Repositories>,
    loading_repos: bool,
    file_worktree: bool,
    loading_defaults: bool,
    workspace_chosen: bool,
    loading: bool,
    files: Option<Result<Vec<String>, ()>>,
    inspector: inspector::Inspector,
    commands: command_menu::CommandMenu,
}

impl Draft {
    #[cfg(any(target_os = "ios", test))]
    pub(super) fn forget_reply_slot(&mut self) {
        self.reply_slot = None;
    }

    pub(super) fn has_menu(&self) -> bool {
        self.menu.is_some()
    }
    pub(super) fn dismiss_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }
    pub(super) fn clear(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Default::default()
        };
    }
    fn current(&self) -> Option<&str> {
        let refs = &self.refs.as_ref()?.refs;
        refs.iter()
            .find(|b| b.current)
            .or_else(|| refs.iter().find(|b| b.is_default))
            .map(|b| b.name.as_str())
    }
}

fn button(id: impl Into<String>, title: impl Into<SharedString>) -> Stateful<Div> {
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(|| id)
        .role(gpui::Role::Button)
        .aria_label(title.into())
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(44.))
}
fn row() -> Div {
    div().flex().items_center().min_w_0()
}
fn permission(mode: &str) -> &'static str {
    match mode {
        "full-access" => "Full access",
        "auto" => "Auto",
        "auto-accept-edits" => "Auto-accept edits",
        _ => "Approval needed",
    }
}
impl App {
    pub(super) fn stash_reply(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.screen, Screen::Thread { .. }) {
            return;
        }
        if self.save_draft_checked(cx) {
            self.discard_draft_uploads();
            return;
        }
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let text = self.input.read(cx).text();
        if !text.is_empty() || !self.draft.attachments.is_empty() {
            self.replies.insert(
                (*owner, id.clone()),
                Reply {
                    context: self.reply_context(&text),
                    text,
                    files: self.draft.attachments.clone(),
                },
            );
        }
        self.discard_draft_uploads();
    }

    fn reply_slot(&self) -> Option<crate::outbox::Slot> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return None;
        };
        let env = self.environments.iter().find(|env| env.id == *owner)?;
        if env.status != Status::Connected
            && let Some(opened) = self.opened()
        {
            return (env.session_saved && opened.operate && opened.row.writable)
                .then(|| {
                    crate::outbox::Slot::for_reply(&env.base, opened.environment.as_deref()?, id)
                })
                .flatten();
        }
        if !env.session_saved
            || !env.access.read
            || !env.access.operate
            || !env.rows.iter().any(|row| row.id == *id && row.writable)
        {
            return None;
        }
        crate::outbox::Slot::for_reply(&env.base, env.info.as_ref()?.environment_id.as_deref()?, id)
    }

    pub(super) fn prepare_next_reply(&mut self) {
        self.draft.reply_slot = self.reply_slot();
    }

    pub(super) fn restore_reply(&mut self, cx: &mut Context<Self>) {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return;
        };
        let key = (*owner, id.clone());
        let slot = self.reply_slot();
        if self.pending.is_some() || (slot.is_some() && self.draft.reply_slot == slot) {
            return;
        }
        if self.draft.reply_slot.is_some() {
            if slot.is_none() {
                return;
            }
            // A server at this address was replaced. Do not reuse the old editor.
            self.discard_draft_uploads();
            self.reset_input(cx);
        }
        self.draft.reply_slot = slot;
        if !self.input.read(cx).text().is_empty() || !self.draft.attachments.is_empty() {
            // Config can arrive after typing has begun.
            if self.draft.reply_slot.is_some() {
                self.save_draft(cx);
            }
            return;
        }
        let reply = if let Some(reply) = self.replies.remove(&key) {
            reply
        } else if let Some(slot) = self.draft.reply_slot.as_ref() {
            match slot.restore() {
                Ok(Some(saved)) => Reply {
                    text: saved.draft.text,
                    files: saved.draft.files,
                    context: saved.draft.options.context,
                },
                Ok(None) => return,
                Err(_) => {
                    self.draft.reply_slot = None;
                    self.send_error = Some("Could not restore the draft on this device.".into());
                    return;
                }
            }
        } else {
            return;
        };
        self.input
            .update(cx, |field, cx| field.reset(&reply.text, cx));
        self.draft.options = Some(LaunchOptions {
            context: reply.context,
            ..Default::default()
        });
        self.draft.attachments = reply.files;
        if self.transcript.is_some() && !self.draft.attachments.is_empty() {
            self.sync_draft_uploads();
        }
    }

    pub(super) fn edit_again(
        &mut self,
        text: String,
        mut files: crate::net::uploads::Files,
        context: Vec<serde_json::Value>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.draft.reply_slot.is_none() {
            self.prepare_next_reply();
        }
        let current = self.input.read(cx).text();
        let kept = (self.draft.options.clone(), self.draft.attachments.clone());
        let mut options = kept.0.clone().unwrap_or_default();
        options.context.extend(context);
        files.append(&mut self.draft.attachments);
        self.draft.options = Some(options);
        self.draft.attachments = files;
        let text = if current.trim().is_empty() {
            text
        } else {
            format!("{text}\n\n{current}")
        };
        self.input.update(cx, |input, cx| input.reset(&text, cx));
        if !self.save_draft_checked(cx) {
            (self.draft.options, self.draft.attachments) = kept;
            self.input.update(cx, |input, cx| input.reset(&current, cx));
            return false;
        }
        self.sync_draft_uploads();
        true
    }

    // Replies share editing tools, but never inherit a new-thread launch or outbox slot.
    pub(super) fn composer_env(&self) -> Option<(&Environment, &Project)> {
        let Screen::Thread { owner, id, .. } = &self.screen else {
            return self.draft_env();
        };
        let env = self.environments.iter().find(|e| e.id == *owner)?;
        let row = env.rows.iter().find(|r| r.id == *id && r.writable)?;
        Some((env, env.projects.iter().find(|p| p.id == row.project_id)?))
    }

    pub(super) fn reply_context(&self, text: &str) -> Vec<serde_json::Value> {
        self.draft
            .options
            .as_ref()
            .map(|o| crate::composer_context::retained(text, &o.context))
            .unwrap_or_default()
    }

    fn draft_env(&self) -> Option<(&Environment, &Project)> {
        let Screen::New { owner, project } = &self.screen else {
            return None;
        };
        let env = self.environments.iter().find(|e| e.id == *owner)?;
        Some((env, env.projects.iter().find(|p| p.id == *project)?))
    }
    pub(super) fn load_draft(&mut self, _cx: &mut Context<Self>) {
        if self.draft_env().is_some_and(|(e, p)| {
            e.info.is_some() || p.repository.is_some() || p.tracks_folders || e.access.files_read
        }) {
            self.request_branches(None);
        }
        self.load_workspace_context(true);
    }
    fn load_workspace_context(&mut self, defaults: bool) {
        let Some((env, p)) = self.draft_env() else {
            return;
        };
        if !env.access.read || !env.access.files_read || p.root.is_empty() || p.scratch {
            return;
        }
        let request = branches::Request {
            epoch: env.access.epoch,
            project: p.id.clone(),
            generation: self.draft.generation,
            cursor: None,
        };
        let owner = env.id;
        let tracked = p.tracks_folders;
        if defaults && Self::workspace_default(env, p).is_none() {
            self.draft.loading_defaults = self
                .commands
                .try_send((
                    owner,
                    Command::DraftDefaults(branches::Defaults(request.clone())),
                ))
                .is_ok();
        }
        if tracked && !self.draft.loading_repos {
            self.draft.loading_repos = self
                .commands
                .try_send((owner, Command::DraftFolders(branches::Folders(request))))
                .is_ok();
        }
    }
    fn workspace_default(env: &Environment, p: &Project) -> Option<bool> {
        env.info
            .as_ref()?
            .threads
            .workspace_default(p, env.rows.iter().any(|row| row.project_id == p.id))
    }
    pub(super) fn draft_defaults(
        &mut self,
        owner: Owner,
        reply: branches::ReadReply<branches::Defaults>,
    ) {
        let r = reply.request.0;
        if self.current_request(owner, r.epoch, &r.project, r.generation) {
            self.draft.loading_defaults = false;
            self.draft.file_worktree = self
                .draft_env()
                .is_some_and(|(env, _)| env.access.files_read)
                && reply.result.unwrap_or_default();
        }
    }
    pub(super) fn draft_folders(
        &mut self,
        owner: Owner,
        reply: branches::ReadReply<branches::Folders>,
    ) {
        let r = reply.request.0;
        if self.current_request(owner, r.epoch, &r.project, r.generation) {
            self.draft.loading_repos = false;
            if self
                .draft_env()
                .is_some_and(|(env, p)| env.access.files_read && p.tracks_folders)
            {
                self.draft.repos = reply.result.ok();
            }
        }
    }
    pub(super) fn draft_worktree(&self) -> Option<&str> {
        let (_, project) = self.draft_env()?;
        let options = self.draft.options.as_ref()?;
        if options.worktree {
            return None;
        }
        let name = options.base_branch.as_deref()?;
        self.draft
            .refs
            .as_ref()?
            .refs
            .iter()
            .find(|b| b.name == name)?
            .worktree
            .as_deref()
            .filter(|path| *path != project.root)
    }
    fn tracks_repositories(&self) -> bool {
        self.draft_env().is_some_and(|(_, p)| p.tracks_folders)
            && self.draft.repos.as_ref().is_none_or(|r| r.tracks_git)
    }
    fn request_branches(&mut self, cursor: Option<u64>) {
        let Some((env, project)) = self.draft_env() else {
            return;
        };
        if self.draft.loading || !env.access.read {
            return;
        }
        let request = branches::Request {
            epoch: env.access.epoch,
            project: project.id.clone(),
            generation: self.draft.generation,
            cursor,
        };
        self.draft.loading = self
            .commands
            .try_send((env.id, Command::Branches(request)))
            .is_ok();
    }
    fn current_request(&self, owner: Owner, epoch: u64, project: &str, generation: u64) -> bool {
        generation == self.draft.generation
            && self.composer_env().is_some_and(|(e, p)| {
                e.id == owner && e.access.epoch == epoch && e.access.read && p.id == project
            })
    }
    pub(super) fn draft_branches(&mut self, owner: Owner, reply: branches::Reply) {
        let r = reply.request;
        if !self.current_request(owner, r.epoch, &r.project, r.generation) {
            return;
        }
        self.draft.loading = false;
        if let Ok(mut page) = reply.result {
            if r.cursor.is_some()
                && let Some(old) = self.draft.refs.as_mut()
            {
                old.refs.append(&mut page.refs);
                old.next_cursor = page.next_cursor;
            } else {
                self.draft.refs = Some(page);
            }
        }
    }
    pub(super) fn draft_files(&mut self, owner: Owner, reply: draft_files::Reply) {
        let r = reply.request;
        if self.current_request(owner, r.epoch, &r.project, r.generation)
            && self
                .composer_env()
                .is_some_and(|(e, _)| e.access.files_read)
        {
            self.draft.files = Some(reply.result);
        }
    }
    fn options(&self, env: &Environment, project: &str, model: &Model) -> LaunchOptions {
        let mut o = self.draft.options.clone().unwrap_or_else(|| {
            env.info
                .as_ref()
                .map(|i| i.threads.launch_options(project, model))
                .unwrap_or_default()
        });
        if let Some(p) = env.projects.iter().find(|p| p.id == project) {
            if !self.draft.workspace_chosen {
                o.worktree = Self::workspace_default(env, p).unwrap_or(self.draft.file_worktree);
            }
            o.worktree &= !p.scratch;
        }
        if let Some(page) = &self.draft.refs {
            o.worktree &= page.is_repo || self.tracks_repositories();
            o.remote &= page.has_remote;
            if !page.is_repo {
                o.base_branch = None;
            }
        }
        o.existing = self.draft_worktree().map(str::to_owned);
        if let (Some(repos), Some(paths)) = (&self.draft.repos, &o.repositories) {
            o.repositories = Some(repos.selected(Some(paths)));
        }
        if o.worktree && o.base_branch.is_none() {
            o.base_branch = self.draft.current().map(str::to_owned);
        }
        o
    }
    pub(super) fn draft_options(
        &self,
        env: &Environment,
        project: &str,
        model: &Model,
    ) -> Result<LaunchOptions, &'static str> {
        let o = self.options(env, project, model);
        if self.draft.loading_defaults && !self.draft.workspace_chosen {
            return Err("Loading…");
        }
        if env
            .info
            .as_ref()
            .is_some_and(|i| !i.threads.allows_launch(project, model, &o))
        {
            return Err("Choose an available model and permission level.");
        }
        if o.worktree
            && o.base_branch.is_none()
            && !self
                .draft
                .refs
                .as_ref()
                .is_some_and(|p| !p.is_repo && self.tracks_repositories())
        {
            return Err("Choose a base branch before creating a worktree.");
        }
        Ok(o)
    }
    fn open_draft_menu(&mut self, menu: Menu, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.draft_voice.is_some() {
            return;
        }
        window.dismiss_virtual_keyboard();
        window.blur(cx);
        self.draft.paste_menu = false;
        self.draft.menu = if self.draft.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        if self.draft.menu == Some(Menu::Branches) && self.draft.refs.is_none() {
            self.request_branches(None);
        }
        if self.draft.menu == Some(Menu::Drafts) {
            self.refresh_saved_drafts(cx);
        }
        if self.draft.menu == Some(Menu::Repositories) {
            self.load_workspace_context(false);
        }
        if self.draft.menu == Some(menu) && matches!(menu, Menu::Git | Menu::Browser) {
            self.open_inspector(menu, cx);
        }
        if self.draft.menu == Some(Menu::Files)
            && let Some((env, p)) = self.composer_env()
            && env.access.files_read
        {
            let req = draft_files::Request {
                epoch: env.access.epoch,
                project: p.id.clone(),
                generation: self.draft.generation,
            };
            self.draft.files = self
                .commands
                .try_send((env.id, Command::DraftFiles(req)))
                .err()
                .map(|_| Err(()));
        }
        cx.notify();
    }
    fn menu_button(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        menu: Menu,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        button(id, title)
            .aria_expanded(self.draft.menu == Some(menu))
            .on_click(cx.listener(move |this, _, w, cx| this.open_draft_menu(menu, w, cx)))
    }
    fn draft_picker(
        &self,
        menu: Menu,
        env: &Environment,
        project: &Project,
        o: &LaunchOptions,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let title = match menu {
            Menu::Context => "Context",
            Menu::Drafts => "All drafts",
            Menu::Models if self.open_row().is_some() => "Thread settings",
            Menu::Models => "Choose model",
            Menu::Projects => "Choose project",
            Menu::Branches => "Branch",
            Menu::Repositories => "Repositories",
            Menu::Files | Menu::Browser => "Files",
            Menu::Git => "Git controls",
            Menu::Options => "Options",
        };
        let mut list = div().flex().flex_col().flex_none().gap_1();
        let choice = |id: String, label: String, selected: bool| {
            controls::row_button(id, label.clone().into())
                .rounded(px(12.))
                .bg(rgb(p.panel))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when(selected, |d| d.child(icons::checkmark(p.accent)))
        };
        match menu {
            Menu::Context => {
                let id = self.draft.focused_context.clone();
                if let Some(record) = o.context.iter().find(|v| v["contextId"] == id.as_str()) {
                    for key in [
                        "label",
                        "title",
                        "path",
                        "pageTitle",
                        "pageUrl",
                        "comment",
                        "targetSummary",
                        "terminalLabel",
                        "text",
                        "excerpt",
                        "content",
                    ] {
                        if let Some(value) = record[key].as_str().filter(|s| !s.is_empty()) {
                            if key == "title" && record["label"] == value {
                                continue;
                            }
                            list = list.child(
                                div()
                                    .p_3()
                                    .rounded(px(12.))
                                    .bg(rgb(p.panel))
                                    .child(value.chars().take(16000).collect::<String>()),
                            );
                        }
                    }
                } else {
                    list = list.child(self.local("Some context is unavailable"));
                }
                list = list.child(
                    choice(
                        "context-remove".into(),
                        self.local("Remove from draft"),
                        false,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.draft.menu = None;
                        app.input
                            .update(cx, |field, cx| field.remove_reference(&id, window, cx));
                        cx.notify();
                    })),
                );
            }
            Menu::Drafts => list = self.saved_drafts(env, project, cx),
            Menu::Models => {
                let chosen = self.chosen_model(env);
                for (idx, m) in env.models.iter().enumerate() {
                    let model = m.clone();
                    list = list.child(
                        choice(
                            format!("model-{idx}"),
                            m.label.clone(),
                            chosen.as_ref() == Some(m),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if matches!(this.screen, Screen::Thread { .. }) {
                                    this.draft.menu = None;
                                    let action = crate::net::queue::Action::Model(model.clone());
                                    this.control_queue(action, window, cx);
                                    cx.notify();
                                    return;
                                }
                                this.model = Some(model.clone());
                                if let Some(options) = &mut this.draft.options
                                && let Some(e) = this.environments.iter().find(
                                    |e| matches!(this.screen,Screen::New{owner,..} if owner==e.id),
                                )
                                && let Some(info) = &e.info
                                && !info
                                    .threads
                                    .launch_modes(&model)
                                    .contains(&options.runtime.as_str())
                            {
                                options.runtime = "approval-required".into();
                            }
                                this.draft.menu = None;
                                this.send_error = None;
                                cx.notify();
                            },
                        )),
                    );
                }
                if env.models.is_empty() {
                    list = list.child(self.local("No available models"));
                }
                if let Some(row) = self.open_row()
                    && let Some(model) = &chosen
                    && let Some(info) = &env.info
                {
                    list = list.child(
                        div()
                            .p_2()
                            .text_color(rgb(p.muted))
                            .child(self.local("Permissions")),
                    );
                    for mode in info.threads.launch_modes(model) {
                        list = list.child(
                            choice(
                                format!("runtime-{mode}"),
                                self.local(permission(mode)),
                                row.runtime == mode,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.draft.menu = None;
                                    let action =
                                        crate::net::queue::Action::Runtime(mode.to_owned());
                                    this.control_queue(action, window, cx);
                                    cx.notify();
                                },
                            )),
                        );
                    }
                }
            }
            Menu::Projects => {
                for e in &self.environments {
                    if !e.access.operate || !e.access.read || e.status != Status::Connected {
                        continue;
                    }
                    let owner = e.id;
                    list = list.child(
                        div()
                            .px_2()
                            .py_1()
                            .text_color(rgb(p.muted))
                            .child(machine_name(e)),
                    );
                    for pr in e.projects.iter().filter(|pr| pr.auto_selectable) {
                        let id = pr.id.clone();
                        list = list.child(
                            choice(
                                format!("draft-project-{owner}-{id}"),
                                pr.title.clone(),
                                owner == env.id && id == project.id,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if matches!(&this.screen,Screen::New{owner:current,project} if *current==owner && project==&id) {
                                        this.draft.menu=None;
                                        cx.notify();
                                        return;
                                    }
                                    this.retarget_draft(owner,id.clone(),cx);
                                },
                            )),
                        );
                    }
                }
            }
            Menu::Options => {
                if matches!(self.screen, Screen::New { .. }) && self.active_slot().is_some() {
                    list = list.child(
                        controls::disclosure_row(
                            "draft-saved",
                            self.local("All drafts"),
                            Some(Icon::Projects.settings("doc.on.doc", p.text)),
                            None,
                            p.muted,
                        )
                        .rounded(px(12.))
                        .bg(rgb(p.panel))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.open_draft_menu(Menu::Drafts, window, cx)
                        })),
                    );
                }
                if env.access.operate && env.access.read && !self.draft.picking {
                    use attachments::Source;
                    let supports_files = env.info.as_ref().is_some_and(|i| i.file_limit > 0);
                    for (source, id, label, icon) in [
                        (Source::Camera, "camera", "Take Photo", "camera"),
                        (Source::Library, "library", "Photo Library", "photo"),
                        (Source::Documents, "files", "Choose Files", "folder"),
                        (Source::Paste, "paste", "Paste", "doc.on.clipboard"),
                    ] {
                        if source == Source::Documents && !supports_files {
                            continue;
                        }
                        list = list.child(
                            choice(format!("draft-attach-{id}"), self.local(label), false)
                                .child(Icon::Projects.sized_symbol(icon, 19., p.text))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.pick_attachment(source, window, cx)
                                })),
                        );
                    }
                }
                if env.access.files_read {
                    list = list.child(
                        choice("add-file".into(), self.local("Mention project file"), false)
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.open_draft_menu(Menu::Files, w, cx)
                            })),
                    );
                }
                if matches!(self.screen, Screen::New { .. }) {
                    list = list.child(
                        div()
                            .p_2()
                            .text_color(rgb(p.muted))
                            .child(self.local("Permissions")),
                    );
                    let modes = self
                        .model
                        .as_ref()
                        .and_then(|m| env.info.as_ref().map(|i| i.threads.launch_modes(m)))
                        .unwrap_or_else(|| vec!["approval-required"]);
                    for mode in modes {
                        let mut next = o.clone();
                        next.runtime = mode.into();
                        list = list.child(
                            choice(
                                format!("runtime-{mode}"),
                                self.local(permission(mode)),
                                o.runtime == mode,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.draft.options = Some(next.clone());
                                    this.draft.menu = None;
                                    cx.notify();
                                },
                            )),
                        );
                    }
                }
            }
            Menu::Git | Menu::Browser => list = self.inspector_list(menu, env, project, cx),
            Menu::Files => {
                list = list.child(
                    div()
                        .p_2()
                        .text_color(rgb(p.muted))
                        .child(self.local("Tap a file to mention it in the prompt.")),
                );
                if !env.access.files_read {
                    list = list.child(self.local("This connection cannot read host files."));
                } else {
                    match &self.draft.files {
                        None => list = list.child(self.local("Loading files…")),
                        Some(Err(())) => list = list.child(self.local("Couldn't load files")),
                        Some(Ok(files)) => {
                            if files.is_empty() {
                                list = list.child(self.local("No files found"));
                            }
                            for (i, file) in files.iter().enumerate() {
                                let path = file.clone();
                                list = list.child(
                                    choice(format!("draft-file-{i}"), file.clone(), false)
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            let mut text = this.input.read(cx).text();
                                            if !text.is_empty()
                                                && !text.ends_with(char::is_whitespace)
                                            {
                                                text.push(' ');
                                            }
                                            text.push_str(&format!("@{path} "));
                                            this.input.update(cx, |field, cx| {
                                                field.set_text(&text, w, cx)
                                            });
                                            this.draft.menu = None;
                                            cx.notify();
                                        })),
                                );
                            }
                        }
                    }
                }
            }
            Menu::Repositories => {
                if let Some(repos) = &self.draft.repos {
                    let selected = repos.selected(o.repositories.as_deref());
                    if repos.paths.is_empty() {
                        list = list.child(self.local("This project tracks no repositories"));
                    } else {
                        list = list.child(self.local(
                            if o.repositories.is_none() && selected.is_empty() {
                                "Choose the repositories this thread works on."
                            } else {
                                "Each gets its own worktree on the thread's branch."
                            },
                        ));
                        let mut actions = row().gap_2();
                        for (id, title, paths) in [
                            ("draft-select-all", "Select all", repos.paths.clone()),
                            ("draft-select-none", "Select none", vec![]),
                        ] {
                            let mut next = o.clone();
                            next.repositories = Some(paths);
                            actions = actions.child(
                                button(id, self.local(title))
                                    .flex_1()
                                    .text_color(rgb(p.accent))
                                    .child(self.local(title))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.draft.options = Some(next.clone());
                                        cx.notify();
                                    })),
                            );
                        }
                        list = list.child(actions);
                    }
                    for (index, path) in repos.paths.iter().enumerate() {
                        let checked = selected.contains(path);
                        let path = path.clone();
                        let label = path
                            .strip_prefix(&project.root)
                            .map(|s| s.trim_start_matches(['/', '\\']))
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&path);
                        let initial = o.clone();
                        list = list.child(
                            choice(format!("draft-repo-{index}"), label.to_owned(), checked)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(repos) = &this.draft.repos {
                                        let mut next = initial.clone();
                                        let mut selected =
                                            repos.selected(next.repositories.as_deref());
                                        if checked {
                                            selected.retain(|p| p != &path);
                                        } else {
                                            selected.push(path.clone());
                                        }
                                        next.repositories = Some(selected);
                                        this.draft.options = Some(next);
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                } else if self.draft.loading_repos {
                    list = list.child(self.local("Loading repositories…"));
                } else {
                    list = list.child(
                        choice("draft-refresh-repos".into(), self.local("Retry"), false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.load_workspace_context(false);
                                cx.notify();
                            }),
                        ),
                    );
                }
            }
            Menu::Branches => {
                if let Some(page) = &self.draft.refs {
                    if o.worktree && page.has_remote {
                        let mut next = o.clone();
                        next.remote = !o.remote;
                        list = list.child(
                            choice(
                                "draft-remote".into(),
                                self.local("Start from remote"),
                                o.remote,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.draft.options = Some(next.clone());
                                    cx.notify();
                                },
                            )),
                        );
                    }
                    if page.refs.is_empty() {
                        list = list.child(self.local("No branches found"));
                    }
                    for (index, b) in page.refs.iter().enumerate() {
                        let mut next = o.clone();
                        let existing = !o.worktree
                            && b.worktree
                                .as_ref()
                                .is_some_and(|path| path != &project.root);
                        next.base_branch = if !o.worktree && b.current && !existing {
                            None
                        } else {
                            Some(b.name.clone())
                        };
                        let selected = o
                            .base_branch
                            .as_deref()
                            .map_or(b.current, |name| name == b.name);
                        list = list.child(
                            choice(
                                format!("branch-{index}"),
                                if existing {
                                    format!("{} · {}", b.name, self.local("Current worktree"))
                                } else {
                                    b.name.clone()
                                },
                                selected,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.draft.workspace_chosen = true;
                                    this.draft.options = Some(next.clone());
                                    this.draft.menu = None;
                                    cx.notify();
                                },
                            )),
                        );
                    }
                    if let Some(cursor) = page.next_cursor
                        && !self.draft.loading
                    {
                        list = list.child(
                            choice("draft-more".into(), self.local("Show more"), false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.request_branches(Some(cursor));
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                } else if !self.draft.loading {
                    list = list.child(
                        choice("draft-retry".into(), self.local("Retry"), false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.request_branches(None);
                                cx.notify();
                            }),
                        ),
                    );
                }
                if self.draft.loading {
                    list = list.child(self.local("Loading branches…"));
                }
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px_3()
            .child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.local(title)),
                    )
                    .child(
                        self.menu_button("close-draft-menu", self.local("Done"), menu, cx)
                            .text_color(rgb(p.accent))
                            .child(self.local("Done")),
                    ),
            )
            .child(
                div()
                    .id(format!("draft-scroll-{title}"))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .child(list),
            )
    }

    fn draft_context(&self, env: &Environment, project: &Project, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let machine = machine_name(env);
        let picker = |id, title: String| {
            self.menu_button(id, title.clone(), Menu::Projects, cx)
                .min_w_0()
                .gap(px(4.))
                .px(px(4.))
                .child(if id == "draft-project" {
                    Icon::Projects.sized_symbol("folder", 14., p.muted)
                } else {
                    icons::machine(env.info.as_deref(), 14., p.muted)
                })
                .child(div().min_w_0().truncate().child(title))
                .child(Chevron::Connection.render(p.muted))
        };
        row()
            .flex_none()
            .debug_selector(|| "draft-compact".into())
            .text_size(px(14.))
            .text_color(rgb(p.muted))
            .child(picker("draft-project", project.title.clone()))
            .child(picker("draft-machine", machine))
    }

    fn draft_hero(&self, env: &Environment, project: &Project, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let machine = machine_name(env);
        let spacer = || div().flex_1();
        let heading = self.local("What should we build in {project}?");
        let (before, after) = heading.split_once("{project}").unwrap_or((&heading, ""));
        let (first, lead) = before
            .trim_end()
            .rfind(' ')
            .map(|i| (&before[..i], &before[i + 1..]))
            .unwrap_or((before, ""));
        let question = column()
            .flex_none()
            .items_center()
            .w_full()
            .px(px(21.))
            .text_size(px(24.))
            .line_height(px(29.))
            .font_weight(crate::MEDIUM)
            .text_center()
            .when(!first.is_empty(), |d| d.child(first.to_owned()))
            .child(
                row()
                    .mt(px(5.))
                    .max_w_full()
                    .child(lead.to_owned())
                    .child(
                        self.menu_button(
                            "draft-project",
                            project.title.clone(),
                            Menu::Projects,
                            cx,
                        )
                        .min_h(px(29.))
                        .max_w(px(250.))
                        .min_w_0()
                        .border_b_1()
                        .border_color(rgb(p.muted))
                        .child(div().truncate().child(project.title.clone())),
                    )
                    .child(after.to_owned()),
            )
            .child(
                self.menu_button("draft-machine", machine.clone(), Menu::Projects, cx)
                    .mt(px(12.))
                    .max_w_full()
                    .gap(px(5.))
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(rgb(p.muted))
                    .child(icons::machine(env.info.as_deref(), 14., p.muted))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(self.local("on {label}").replace("{label}", &machine)),
                    )
                    .child(Chevron::Connection.render(p.muted)),
            );
        column()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .child(spacer())
            .child(question)
            .child(spacer())
            .child(spacer())
    }
    fn draft_toolbar(&self, env: &Environment, options: &LaunchOptions, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut line = row()
            .flex_wrap()
            .px(px(10.))
            .text_size(px(14.))
            .text_color(rgb(p.muted))
            .gap(px(4.));
        if self
            .draft
            .refs
            .as_ref()
            .is_some_and(|page| page.is_repo || self.tracks_repositories())
            && self.draft_env().is_some_and(|(_, p)| !p.scratch)
        {
            let label = self.local(if options.worktree {
                "New worktree"
            } else if options.existing.is_some() {
                "Current worktree"
            } else {
                "Current checkout"
            });
            let mut next = options.clone();
            next.worktree = !options.worktree;
            next.base_branch = None;
            next.existing = None;
            let workspace = button("draft-workspace", label.clone())
                .gap(px(5.))
                .px(px(4.))
                .child(Icon::Monitor.sized_symbol(
                    if options.worktree {
                        "rectangle.stack.badge.plus"
                    } else {
                        "desktopcomputer"
                    },
                    15.,
                    p.muted,
                ))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.draft.workspace_chosen = true;
                    this.draft.options = Some(next.clone());
                    cx.notify();
                }));
            line = line.child(workspace);
            if options.worktree && env.access.files_read && self.tracks_repositories() {
                let label = match &self.draft.repos {
                    Some(repos) if !repos.paths.is_empty() => {
                        let count = repos.selected(options.repositories.as_deref()).len();
                        if count == 0 && options.repositories.is_none() {
                            self.local("Choose repositories")
                        } else if count == 0 {
                            self.local("No repositories")
                        } else if count == repos.paths.len() {
                            self.local("All repositories")
                        } else {
                            format!("{} ({count})", self.local("Repositories"))
                        }
                    }
                    _ => self.local("Repositories"),
                };
                line = line.child(
                    self.menu_button("draft-repositories", label.clone(), Menu::Repositories, cx)
                        .max_w_full()
                        .min_w_0()
                        .gap(px(4.))
                        .child(Icon::Projects.sized_symbol("folder", 14., p.muted))
                        .child(div().truncate().child(label))
                        .child(Chevron::Connection.render(p.muted)),
                );
            }
            if self.draft.refs.as_ref().is_some_and(|page| page.is_repo) {
                let name = options
                    .base_branch
                    .as_deref()
                    .or_else(|| self.draft.current())
                    .unwrap_or_default();
                let label = if name.is_empty() {
                    self.local("Choose branch")
                } else if options.worktree {
                    self.local(if options.remote {
                        "From {branchName} (remote)"
                    } else {
                        "From {branchName}"
                    })
                    .replace("{branchName}", name)
                } else {
                    name.to_owned()
                };
                let branch = self
                    .menu_button("draft-branch", label.clone(), Menu::Branches, cx)
                    .max_w_full()
                    .min_w_0()
                    .gap(px(5.))
                    .px(px(4.))
                    .child(Icon::Projects.sized_symbol("arrow.triangle.branch", 14., p.muted))
                    .child(div().truncate().child(label))
                    .child(Chevron::Connection.render(p.muted));
                line = line.child(branch);
            } else if options.worktree {
                line = line.child(self.local("Each repository starts from its own default branch"));
            }
        } else if self.draft.loading {
            line = line.child(self.local("Loading branches…"));
        } else if self.draft.refs.is_none() && env.info.is_some() {
            line = line.child(
                self.menu_button("draft-branch", self.local("Branch"), Menu::Branches, cx)
                    .child(self.local("Choose branch")),
            );
        }
        if options.runtime != "approval-required" {
            let name = self.local(permission(&options.runtime));
            line = line.child(
                self.menu_button("draft-runtime", name.clone(), Menu::Options, cx)
                    .text_color(rgb(p.accent))
                    .child(name),
            );
        }
        line
    }
    pub(super) fn thread_composer_picker(&self, cx: &Context<Self>) -> Option<Div> {
        let menu = self.draft.menu?;
        let (env, project) = self.composer_env()?;
        let options = self.draft.options.as_ref();
        Some(self.draft_picker(
            menu,
            env,
            project,
            options.unwrap_or(&LaunchOptions::default()),
            cx,
        ))
    }

    pub(super) fn thread_editor(&self, env: &Environment, cx: &Context<Self>) -> Div {
        column()
            .flex_none()
            .when(self.draft.paste_menu && self.draft_voice.is_none(), |d| {
                d.child(self.edit_menu(cx))
            })
            .child(self.composer_card(env, cx))
    }

    fn composer_card(&self, env: &Environment, cx: &Context<Self>) -> Div {
        div()
            .relative()
            .child(self.draft_composer(env, cx))
            .children(self.command_popover(cx))
    }

    pub(super) fn composer_ready(&self, cx: &Context<Self>) -> bool {
        self.pending.is_none()
            && !self.draft.picking
            && self.draft_voice.is_none()
            && !self.has_failed_upload()
            && (!self.input.read(cx).text().trim().is_empty() || !self.draft.attachments.is_empty())
    }

    // The thread keeps its own model; the draft's applies to threads not started yet.
    pub(super) fn chosen_model(&self, env: &Environment) -> Option<Model> {
        if matches!(self.screen, Screen::New { .. }) {
            return self
                .model
                .as_ref()
                .filter(|m| env.models.contains(m))
                .cloned();
        }
        let (instance, slug) = self.open_row()?.model.clone()?;
        Some(
            env.models
                .iter()
                .find(|m| m.instance_id == instance && m.slug == slug)
                .cloned()
                .unwrap_or(Model {
                    label: slug.clone(),
                    instance_id: instance,
                    slug,
                }),
        )
    }

    /// Whether the next message compacts a conversation the provider no longer has cached.
    fn compact_toggle(&self, env: &Environment, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let empty =
            self.input.read(cx).text().trim().is_empty() && self.draft.attachments.is_empty();
        if empty && self.queue.waits() {
            return None;
        }
        let tokens = crate::usage_data::format_tokens(self.idle_tokens("")? as f64);
        let keeps = self.keeps_history();
        let p = self.settings.prefs.appearance.palette();
        let color = if keeps { p.muted } else { p.text };
        let label = self
            .local(if keeps {
                "Next send keeps all {tokens} tokens of history"
            } else {
                "Next send compacts {tokens} tokens of history first"
            })
            .replace("{tokens}", &tokens);
        let allowed = env.access.operate;
        Some(
            button("compact-first", label)
                .flex_none()
                .px(px(7.))
                .gap(px(7.))
                .rounded(px(12.))
                .child(icons::feed(
                    "arrow.down.right.and.arrow.up.left",
                    16.,
                    color,
                ))
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(crate::MEDIUM)
                        .text_color(rgb(color))
                        .child(tokens),
                )
                .map(|d| {
                    if !allowed {
                        return d.opacity(0.45);
                    }
                    d.active(|s| s.bg(rgb(p.subtle)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.keep_history(!keeps);
                            cx.notify();
                        }))
                }),
        )
    }

    fn composer_model_button(
        &self,
        env: &Environment,
        expanded: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let light = self.settings.prefs.appearance.is_light();
        let p = self.settings.prefs.appearance.palette();
        let edited = self.queue.edited();
        let model = match edited {
            Some((_, draft)) if draft.model.is_some() => draft.model.clone(),
            Some((row, _)) if !row.follows_thread => self.queued_model(row),
            _ => self.chosen_model(env),
        };
        let driver = model.as_ref().map(|m| {
            env.info
                .as_ref()
                .and_then(|i| i.providers.iter().find(|v| v.instance == m.instance_id))
                .map(|v| v.driver.as_str())
                .or_else(|| self.open_row().map(|row| row.provider.as_str()))
                .filter(|driver| !driver.is_empty())
                .unwrap_or(m.instance_id.as_str())
        });
        let name = model
            .as_ref()
            .map(|m| m.label.clone())
            .unwrap_or_else(|| self.local("Choose model"));
        // The icon already names the provider.
        let short = name
            .split_once(" · ")
            .map_or(name.clone(), |(_, model)| model.into());
        let control = if edited.is_some() {
            self.opens_popup(
                button("queue-model", name.clone()),
                Kind::QueueModel,
                false,
                cx,
            )
        } else {
            self.menu_button("pick-model", name.clone(), Menu::Models, cx)
        };
        control
            .px(px(7.))
            .gap(px(7.))
            .map(|d| {
                if expanded {
                    d.min_w_0().max_w(px(190.))
                } else {
                    d.flex_none()
                }
            })
            .child(if let Some(driver) = driver {
                icons::provider_sized(driver, light, 16.)
            } else {
                Icon::Account.sized_symbol("cpu", 16., p.text)
            })
            .when(expanded, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(14.))
                        .line_height(px(19.))
                        .font_weight(crate::MEDIUM)
                        .child(short),
                )
            })
            .child(Chevron::Chip.render(p.text))
    }

    pub(super) fn composer_blocked(&self) -> bool {
        matches!(self.screen, Screen::Thread { .. })
            && matches!(
                self.route(self.settings.prefs.queue),
                outgoing::Route::Blocked(_)
            )
    }

    fn send_slot(&self, env: &Environment, cx: &Context<Self>) -> Stateful<Div> {
        let a = &self.settings.prefs.appearance;
        let p = a.palette();
        let new = matches!(self.screen, Screen::New { .. });
        let empty =
            self.input.read(cx).text().trim().is_empty() && self.draft.attachments.is_empty();
        let circle = |fill: gpui::Rgba| {
            div()
                .size(px(30.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(fill)
        };
        let idle = appearance::tint(p.text, 0.12);
        let action = |symbol, enabled: bool| {
            circle(if enabled { rgb(p.accent) } else { idle }).child(
                icons::composer_action(symbol, 16., if enabled { p.on_accent() } else { p.text })
                    .when(!enabled, |d| d.opacity(0.38)),
            )
        };
        if !new && self.queue.edited().is_some() {
            let ready = self.queue_edit_ready(cx) && self.destination(false).is_ok();
            let saving = self.queue.pending;
            return button("save-queue-edit", self.local("Update queued message"))
                .w(px(40.))
                .flex_none()
                .child(if saving {
                    circle(idle).child(self.spinner(16., p.muted, cx))
                } else {
                    action("checkmark", ready)
                })
                .when(ready, |d| {
                    d.on_click(cx.listener(|app, _, window, cx| app.save_queue_edit(window, cx)))
                });
        }
        if !new && empty && self.stoppable() {
            let enabled = self.can_stop();
            return button("stop-run", self.local("Stop agent"))
                .w(px(40.))
                .flex_none()
                .child(circle(rgb(p.danger_bg)).child(icons::composer_action(
                    "stop.fill",
                    16.,
                    p.danger,
                )))
                .when(!enabled, |d| d.opacity(0.4))
                .when(enabled, |d| {
                    d.on_click(cx.listener(|app, _, window, cx| app.stop_run(window, cx)))
                });
        }
        if !new && empty && self.queue.waits() {
            let enabled = !self.queue.pending && self.destination(false).is_ok();
            return button("resume-thread", self.local("Resume thread"))
                .w(px(40.))
                .flex_none()
                .child(action("play", enabled))
                .when(enabled, |d| {
                    d.on_click(cx.listener(|app, _, window, cx| {
                        app.control_queue(crate::net::queue::Action::Resume, window, cx)
                    }))
                });
        }
        let running = !new && self.running_turn();
        let queue = !new && (self.settings.prefs.queue || self.must_queue());
        let allowed = if new {
            self.destination(false).is_ok()
        } else {
            !self.composer_blocked() && !self.queue.busy()
        };
        let enabled = self.composer_ready(cx) && allowed;
        let (title, symbol) = if running {
            if queue {
                ("Queue", "list.number")
            } else {
                ("Steer", "arrow.turn.left.up")
            }
        } else if self.draft_uploading() || env.status != Status::Connected {
            ("Queue", "tray.and.arrow.up")
        } else {
            ("Send", "arrow.up")
        };
        let sending = !new && self.pending.is_some();
        button("send", self.local(if sending { "Sending…" } else { title }))
            .w(px(40.))
            .flex_none()
            .child(if sending {
                circle(idle).child(self.spinner(16., p.muted, cx))
            } else {
                action(symbol, enabled)
            })
            .when(enabled, |d| {
                d.on_click(cx.listener(move |this, _, window, cx| this.send(queue, window, cx)))
            })
            .when(enabled && running && !self.must_queue(), |d| {
                self.opens_popup(d, Kind::Send, true, cx)
                    .aria_description(self.local("Choose how to send this message"))
            })
    }

    fn draft_composer(&self, env: &Environment, cx: &Context<Self>) -> Div {
        if let Some(bar) = self.draft_voice_bar(cx) {
            return bar;
        }
        let a = &self.settings.prefs.appearance;
        let p = a.palette();
        let light = a.is_light();
        let new = matches!(self.screen, Screen::New { .. });
        let edited = (!new).then(|| self.queue.edited()).flatten();
        let editing = edited.is_some();
        let field = edited.map_or_else(|| self.input.clone(), |(_, draft)| draft.field.clone());
        let typed = field.clone();
        let locked = !new && (self.pending.is_some() || (editing && self.queue.pending));
        let expanded = field.read(cx).wraps();
        let live = env.status == Status::Connected && env.access.operate && env.access.read;
        let editor = div()
            .min_w_0()
            .map(|d| {
                if expanded {
                    d.w_full().pl(px(12.25)).pr(px(7.)).pt(px(8.)).pb(px(8.5))
                } else {
                    d.flex_1().pl(px(6.)).py(px(10.))
                }
            })
            .debug_selector(|| "message-input".into())
            .id(if new {
                "new-thread-input"
            } else {
                "thread-input"
            })
            .when(!editing, |d| {
                d.on_click(cx.listener(|app, event: &gpui::ClickEvent, window, cx| {
                    let Some(id) = app.input.read(cx).reference_at(event.position()) else {
                        window.focus(&app.input.read(cx).focus_handle(cx), cx);
                        window.request_virtual_keyboard();
                        return;
                    };
                    if let Some(quote) = crate::quote::Quote::parse(&id) {
                        app.open_quote(quote, Some(id), window, cx);
                    } else if !app.preview_reference(&id, window, cx) {
                        app.draft.focused_context = id;
                        app.open_draft_menu(Menu::Context, window, cx);
                    }
                }))
            })
            .relative()
            .child(field)
            .when(self.draft.importing && !editing, |d| {
                d.child(
                    div()
                        .debug_selector(|| "copying-context".into())
                        .py(px(7.))
                        .text_size(px(13.))
                        .line_height(px(17.))
                        .text_color(rgb(p.muted))
                        .child(self.local("Copying context…")),
                )
            })
            .map(|d| {
                #[cfg(all(target_os = "ios", not(test)))]
                let d = d.children(self.drop_target(cx));
                d
            })
            .when(
                !editing && env.access.operate && env.access.read && !self.draft.picking,
                |d| {
                    let show = cx.listener(|app, event: &gpui::LongPressEvent, window, cx| {
                        app.show_edit_menu(event.start_position, window, cx);
                    });
                    d.child(
                        gpui::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                window.on_mouse_event(
                                    move |e: &gpui::LongPressEvent, phase, window, cx| {
                                        if phase == gpui::DispatchPhase::Capture
                                            && e.phase == gpui::TouchPhase::Started
                                            && bounds.contains(&e.start_position)
                                        {
                                            window.prevent_default();
                                            show(e, window, cx);
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                },
            );
        let plus = if new {
            self.menu_button("draft-options", self.local("Options"), Menu::Options, cx)
        } else {
            let attach = live && !self.draft.picking && self.composer_env().is_some();
            self.opens_popup(
                button("draft-options", self.local("Add attachment")),
                Kind::Attach,
                false,
                cx,
            )
            .when(!attach, |d| d.opacity(0.5))
        }
        .w(px(40.))
        .flex_none()
        .child(Icon::Plus.sized_symbol("plus", 20., p.text));
        let controls = row()
            .flex_shrink_0()
            .max_w_full()
            .when(!new && !editing, |d| {
                d.children(self.compact_toggle(env, cx))
            })
            .when(
                new || self.open_row().is_some_and(|row| row.model.is_some()),
                |d| {
                    d.child(
                        self.composer_model_button(env, expanded, cx)
                            .when(!live, |d| d.opacity(0.4)),
                    )
                },
            )
            .when(
                !editing && crate::dictation::available() && !self.composer_blocked(),
                |d| d.child(self.draft_mic(cx)),
            )
            .child(self.send_slot(env, cx));
        let surface = div()
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .min_h(px(48.))
            .p(px(1.))
            .rounded(px(27.))
            .border_1()
            .border_color(rgb(if light { 0xffffff } else { 0x3c3c3d }))
            .bg(if light {
                gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(rgb(0xf8f8f8), 0.),
                    gpui::linear_color_stop(rgb(0xfcfcfc), 0.6),
                )
            } else {
                rgb(0x292929).into()
            })
            .shadow(vec![gpui::BoxShadow {
                color: appearance::tint(0, if light { 0.15 } else { 0.35 }).into(),
                offset: gpui::point(px(0.), px(6.)),
                blur_radius: px(28.),
                spread_radius: px(0.),
                inset: false,
            }])
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if !typed.read(cx).focus_handle(cx).is_focused(window) {
                        return;
                    }
                    if !editing && let Some(edit) = edit_menu::Edit::shortcut(key) {
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            this.perform_edit(edit, window, cx);
                        }
                        return;
                    }
                    if key.key != "enter" {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    if key.modifiers.platform
                        || (!key.modifiers.shift && !this.settings.prefs.newline)
                    {
                        if editing && !event.is_held {
                            this.save_queue_edit(window, cx);
                        } else if !event.is_held {
                            let queue = matches!(this.screen, Screen::Thread { .. })
                                && this.settings.prefs.queue;
                            let alternate = key.modifiers.platform && this.running_turn();
                            this.send(queue ^ alternate, window, cx);
                        }
                    } else {
                        typed.update(cx, |input, cx| input.newline(window, cx));
                    }
                }),
            );
        let shelf: Vec<_> = if !self.shelf.open {
            vec![]
        } else if editing {
            self.queue_edit_files(cx)
        } else {
            self.draft_tiles(cx).into_iter().collect()
        };
        let small = (!self.shelf.open).then(|| self.small_tiles(cx)).flatten();
        let surface = surface
            .when(!shelf.is_empty(), |d| {
                d.child(
                    column()
                        .flex_none()
                        .px(px(12.))
                        .pt(px(6.5))
                        .pb(px(8.75))
                        .gap(px(7.))
                        .children(shelf),
                )
            })
            .children((!editing).then(|| self.failed_upload_note()).flatten());
        let surface = if expanded {
            surface.child(editor).child(
                row()
                    .mt(px(4.))
                    .h(px(44.))
                    .child(plus)
                    .children(small)
                    .child(div().flex_1())
                    .child(controls),
            )
        } else {
            surface.child(
                row()
                    .child(plus)
                    .child(editor)
                    .children(small)
                    .child(controls),
            )
        };
        // Success clears the editor, so typing into it before the answer would be lost.
        surface.when(locked, |d| {
            d.child(
                div()
                    .debug_selector(|| "composer-locked".into())
                    .absolute()
                    .inset_0()
                    .occlude(),
            )
        })
    }
    pub(super) fn new_thread_screen(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let mut header = row()
            .h(px(52.))
            .px(px(17.5))
            .flex_none()
            .gap(px(11.))
            .child(self.back_button("cancel-new", "Back", cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight(800.))
                    .text_size(px(18.))
                    .child(self.local("New thread")),
            );
        let Some((env, project)) = self.draft_env() else {
            if let Some(editor) = self.offline_editor(cx) {
                return column().size_full().child(header).child(editor);
            }
            return column()
                .child(header)
                .child(self.local("Project unavailable"));
        };
        let o = self
            .model
            .as_ref()
            .map(|m| self.options(env, &project.id, m))
            .unwrap_or_default();
        let controls = row()
            .rounded_full()
            .bg(rgb(if self.settings.prefs.appearance.is_light() {
                0xeeeeef
            } else {
                0x292929
            }))
            .border_1()
            .border_color(rgb(p.line))
            .px(px(4.))
            .child(
                self.menu_button("draft-git", self.local("Git controls"), Menu::Git, cx)
                    .w(px(44.))
                    .child(
                        Icon::Projects
                            .settings("point.topleft.down.curvedto.point.bottomright.up", p.text),
                    ),
            )
            .child(
                self.menu_button("draft-files", self.local("Files"), Menu::Browser, cx)
                    .w(px(44.))
                    .child(Icon::Projects.settings("folder", p.text))
                    .when(!env.access.files_read, |d| d.opacity(0.42)),
            );
        header = header.child(controls);
        let mut screen = column().flex_1().min_h_0().child(header);
        if let Some(menu) = self.draft.menu {
            return screen.child(self.draft_picker(menu, env, project, &o, cx));
        }
        let insets = window.insets();
        let available = window.viewport_size().height
            - insets.safe_area.top
            - insets.safe_area.bottom.max(insets.ime.bottom);
        let compact = available < px(380.);
        screen = if compact {
            screen.child(div().flex_1().min_h_0())
        } else {
            screen.child(self.draft_hero(env, project, cx))
        };
        let mut bottom = column().flex_none().px(px(10.));
        if compact && self.draft_voice.is_none() {
            bottom = bottom.child(self.draft_context(env, project, cx));
        }
        if let Some(error) = self.send_error.as_deref().or_else(|| {
            self.destination(false)
                .err()
                .filter(|_| !self.draft.loading)
        }) {
            bottom = bottom.child(
                div()
                    .px_3()
                    .text_size(px(14.))
                    .text_color(rgb(p.danger))
                    .child(self.local(error)),
            );
        }
        if self.pending.is_some() {
            return screen.child(bottom.child(self.local(if self.draft_uploading() {
                "Queued"
            } else {
                "Sending…"
            })));
        }
        if self.draft_voice.is_none() {
            bottom = bottom.child(self.draft_toolbar(env, &o, cx));
        }
        // Extra workspace rows and attachments can exceed the space above a landscape keyboard.
        // Keep the editor at the bottom and let the context controls scroll independently.
        screen
            .child(
                div()
                    .id("draft-controls")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(bottom),
            )
            .child(
                div()
                    .relative()
                    .flex_none()
                    .px(px(10.))
                    .pb(px(3.))
                    .when(self.draft.paste_menu && self.draft_voice.is_none(), |d| {
                        d.child(self.edit_menu(cx))
                    })
                    .child(self.composer_card(env, cx))
                    .child(shadow_edge(p.bg, 3.)),
            )
    }
}

/// Fades the composer shadow out where the page is clipped at the safe area.
pub(super) fn shadow_edge(bg: u32, height: f32) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(height))
        .bg(gpui::linear_gradient(
            180.,
            gpui::linear_color_stop(appearance::tint(bg, 0.), 0.),
            gpui::linear_color_stop(rgb(bg), 1.),
        ))
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}
pub(super) fn machine_name(env: &Environment) -> String {
    env.info
        .as_ref()
        .and_then(|i| i.name.clone())
        .or_else(|| env.name.clone())
        .or_else(|| {
            url::Url::parse(&env.base)
                .ok()?
                .host_str()
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "Environment".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::shell_model::Shell;
    use serde_json::json;
    #[gpui::test]
    fn draft_layout_and_checkout_change_keep_the_message_and_ignore_prior_refs(
        cx: &mut gpui::TestAppContext,
    ) {
        let (tx, rx) = async_channel::unbounded();
        let (view,cx)=cx.add_window_view(|window,cx|{
window.resize(gpui::size(px(390.),px(844.)));
let mut app=App::new(tx,window,cx);
let mut env=Environment::new(1,"https://example.test".into());
env.status=Status::Connected;
env.access=Access{read:true,operate:true,epoch:3,..Default::default()};
let mut shell=Shell::default();
shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"a","title":"Alpha","workspaceRoot":"/alpha"},{"id":"b","title":"Beta","workspaceRoot":"/beta"}],"threads":[]}}));
env.projects=shell.projects();
let config=json!({"settings":{"defaultThreadEnvMode":"worktree"},"providers":[{"instanceId":"example","enabled":true,"status":"ready","models":[{"slug":"example"}]}]});
env.info=Some(Box::new(crate::environment_settings::Info::decode(&config)));
env.models=crate::compose::models(&config);
app.environments.push(env);
app.begin_thread(1,"a".into(),cx);
app
});
        let (1, Command::Branches(request)) = rx.try_recv().unwrap() else {
            panic!("expected branches")
        };
        let page = branches::Page {
            is_repo: true,
            has_remote: true,
            next_cursor: None,
            refs: vec![
                branches::Branch {
                    worktree: None,
                    name: "main".into(),
                    current: true,
                    is_default: true,
                },
                branches::Branch {
                    name: "feature".into(),
                    current: false,
                    is_default: false,
                    worktree: Some("/linked".into()),
                },
            ],
        };
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Branches(branches::Reply {
                    request: request.clone(),
                    result: Ok(page.clone()),
                }),
                cx,
            )
        });
        draw(cx);
        let hero = cx.debug_bounds("draft-project").unwrap();
        let toolbar = cx.debug_bounds("draft-branch").unwrap();
        let input = cx.debug_bounds("message-input").unwrap();
        assert!(
            hero.top() > px(180.) && hero.bottom() < px(440.),
            "{hero:?}"
        );
        assert!(
            toolbar.top() > px(580.) && toolbar.bottom() <= input.top(),
            "{toolbar:?} {input:?}"
        );
        assert!(input.size.width > px(130.));
        view.update(cx, |app, _| {
            let Destination::New { options, .. } = app.destination(false).unwrap().2 else {
                unreachable!()
            };
            assert!(options.worktree && options.remote);
            assert_eq!(options.base_branch.as_deref(), Some("main"));
        });
        tap(cx, "draft-workspace");
        view.update(cx, |app, _| {
            let Destination::New { options, .. } = app.destination(false).unwrap().2 else {
                unreachable!()
            };
            assert!(!options.worktree && options.base_branch.is_none());
        });
        tap(cx, "draft-branch");
        tap(cx, "branch-1");
        view.update(cx, |app, _| {
            let Destination::New { options, .. } = app.destination(false).unwrap().2 else {
                unreachable!()
            };
            assert_eq!(options.existing.as_deref(), Some("/linked"));
            assert_eq!(options.base_branch.as_deref(), Some("feature"));
        });
        tap(cx, "message-input");
        cx.simulate_input("keep this");
        draw(cx);
        let position = cx.debug_bounds("message-input").unwrap().center();
        cx.simulate_event(gpui::LongPressEvent {
            phase: gpui::TouchPhase::Started,
            start_position: position,
            position,
        });
        draw(cx);
        assert!(cx.debug_bounds("draft-paste").is_some());
        tap(cx, "dismiss-paste");
        assert!(cx.debug_bounds("draft-paste").is_none());
        cx.simulate_resize(gpui::size(px(390.), px(380.)));
        draw(cx);
        assert!(cx.debug_bounds("draft-compact").is_none());
        cx.simulate_resize(gpui::size(px(390.), px(320.)));
        draw(cx);
        let compact = cx.debug_bounds("draft-compact").unwrap();
        assert!(compact.bottom() <= cx.debug_bounds("draft-workspace").unwrap().top());
        assert!(cx.debug_bounds("message-input").unwrap().bottom() <= px(320.));
        tap(cx, "draft-project");
        view.update(cx, |app, _| {
            let env = &mut app.environments[0];
            env.access.files_read = true;
            env.projects
                .iter_mut()
                .find(|p| p.id == "b")
                .unwrap()
                .tracks_folders = true;
            env.info = Some(Box::new(crate::environment_settings::Info::decode(
                &json!({"settings":{}}),
            )));
        });
        tap(cx, "draft-project-1-b");
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Branches(branches::Reply {
                    request,
                    result: Ok(page),
                }),
                cx,
            );
            assert!(app.draft.refs.is_none());
            assert_eq!(app.input.read(cx).text(), "keep this");
        });
        let (1, Command::Branches(branches_request)) = rx.try_recv().unwrap() else {
            panic!("branches")
        };
        let (1, Command::DraftDefaults(defaults)) = rx.try_recv().unwrap() else {
            panic!("defaults")
        };
        let (1, Command::DraftFolders(folders)) = rx.try_recv().unwrap() else {
            panic!("folders")
        };
        view.update(cx, |app, cx| {
            app.apply(
                1,
                Update::Branches(branches::Reply {
                    request: branches_request,
                    result: Ok(branches::Page {
                        is_repo: false,
                        has_remote: false,
                        next_cursor: None,
                        refs: vec![],
                    }),
                }),
                cx,
            );
            assert!(app.destination(false).is_err());
            app.apply(
                1,
                Update::DraftDefaults(branches::ReadReply {
                    request: defaults,
                    result: Ok(true),
                }),
                cx,
            );
            app.apply(
                1,
                Update::DraftFolders(branches::ReadReply {
                    request: folders,
                    result: Ok(branches::Repositories {
                        tracks_git: true,
                        paths: vec!["/beta/a".into(), "/beta/b".into()],
                    }),
                }),
                cx,
            );
        });
        cx.simulate_resize(gpui::size(px(390.), px(844.)));
        draw(cx);
        tap(cx, "draft-repositories");
        tap(cx, "draft-repo-1");
        tap(cx, "close-draft-menu");
        view.update(cx, |app, _| {
            let Destination::New { options, .. } = app.destination(false).unwrap().2 else {
                unreachable!()
            };
            assert!(
                options.worktree && options.base_branch.is_none() && options.existing.is_none()
            );
            assert_eq!(options.repositories.unwrap(), ["/beta/a"]);
            app.draft
                .attachments
                .push(std::sync::Arc::new(crate::net::uploads::Picked {
                    name: "image.png".into(),
                    mime: "image/png".into(),
                    path: Default::default(),
                    size: 32,
                    is_pasted_text: false,
                    reference: None,
                }));
        });
        draw(cx);
        tap(cx, "draft-project");
        tap(cx, "draft-project-1-a");
        assert!(cx.debug_bounds("preview-attachment-0").is_some());
        assert!(cx.debug_bounds("remove-attachment-0").is_none());
        view.update_in(cx, |app, window, cx| {
            app.input.read(cx).focus_handle(cx).focus(window, cx);
        });
        draw(cx);
        tap(cx, "remove-attachment-0");
        assert!(cx.debug_bounds("preview-attachment-0").is_none());
        view.update(cx, |app, cx| {
            assert_eq!(app.input.read(cx).text(), "keep this")
        });
    }
}
