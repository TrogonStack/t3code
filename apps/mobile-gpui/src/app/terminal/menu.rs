//! The terminal menus: from the thread's header, and from the page itself.
use super::*;
use crate::app::popup::Item;
use crate::terminal_session::{Script, basename, number};

const LINE: &str = "terminal-status";
const NEW: &str = "terminal-new";
const SMALLER: &str = "terminal-smaller";
const LARGER: &str = "terminal-larger";
const SESSION: &str = "terminal-session:";
const SCRIPT: &str = "terminal-script:";

impl App {
    /// Whether the open thread has a folder to open a shell in, and the connection may see it.
    pub(in crate::app) fn opens_terminals(&self) -> bool {
        self.thread_folder().is_some()
            && self
                .terminal_reach()
                .is_some_and(|reach| reach.read || reach.operate)
    }

    pub(super) fn terminal_label(&self, id: &str) -> String {
        let summary = self.terminal_sessions().iter().find(|s| s.id == id);
        match (summary.and_then(Summary::process), number(id)) {
            (Some(process), _) => process.to_owned(),
            (None, Some(number)) => format!("Terminal {number}"),
            (None, None) => id.to_owned(),
        }
    }

    fn terminal_items_of(&self, current: Option<&str>) -> Vec<Item> {
        let mut sessions: Vec<_> = self
            .terminal_sessions()
            .iter()
            .filter(|s| s.status.live() || Some(s.id.as_str()) == current)
            .map(|s| (s.id.as_str(), s.cwd.as_str(), s.status, s.busy))
            .collect();
        if let (Some(current), Some(session)) = (current, &self.terminal.session)
            && !sessions.iter().any(|(id, ..)| *id == current)
        {
            let cwd = session.run.place.as_ref().map_or("", |place| &place.cwd);
            sessions.push((current, cwd, session.run.buffer.status, false));
        }
        sessions.sort_by(|a, b| session::natural(a.0, b.0));
        sessions
            .into_iter()
            .map(|(id, cwd, status, busy)| {
                let status = self.local(status.label(busy));
                let folder = basename(cwd);
                Item {
                    id: format!("{SESSION}{id}"),
                    label: self.terminal_label(id),
                    detail: Some(if folder.is_empty() {
                        status
                    } else {
                        format!("{status} · {folder}")
                    }),
                    icon: Some("terminal"),
                    selected: Some(id) == current,
                    ..Default::default()
                }
            })
            .collect()
    }

    fn new_terminal_item(&self, detail: String, operate: bool) -> Item {
        Item {
            id: NEW.into(),
            label: self.local("Open new terminal"),
            detail: Some(detail),
            icon: Some("plus"),
            disabled: !operate,
            ..Default::default()
        }
    }

    fn thread_scripts(&self) -> Vec<Script> {
        let Some((env, detail)) = self.thread_env().zip(self.thread_detail()) else {
            return vec![];
        };
        let project = detail.facts.project.as_str();
        let own = env.projects.iter().find(|p| p.id == project);
        let own = own.map_or(&[][..], |project| &project.scripts);
        match &env.info {
            Some(info) => info.features.scripts.of(project, own),
            None => own.to_vec(),
        }
    }

    pub(in crate::app) fn terminal_menu(&self) -> Vec<Item> {
        let operate = self.terminal_reach().is_some_and(|reach| reach.operate);
        let mut terminals = self.terminal_items_of(None);
        let shell = self.local("Start another shell for this thread");
        terminals.push(self.new_terminal_item(shell, operate));
        let mut scripts: Vec<_> = self
            .thread_scripts()
            .into_iter()
            .map(|script| {
                let label = match (script.setup, script.on_settle) {
                    (true, true) => "{name} (setup, on settle)",
                    (true, false) => "{name} (setup)",
                    (false, true) => "{name} (on settle)",
                    (false, false) => "{name}",
                };
                Item {
                    id: format!("{SCRIPT}{}", script.id),
                    label: self.local(label).replace("{name}", &script.name),
                    detail: Some(script.command),
                    icon: Some(script.icon),
                    disabled: !operate,
                    ..Default::default()
                }
            })
            .collect();
        if scripts.is_empty() {
            scripts.push(Item {
                label: self.local("No project scripts"),
                detail: Some(self.local("This project has no saved scripts yet")),
                icon: Some("play"),
                disabled: true,
                ..Default::default()
            });
        }
        vec![Item::group(terminals), Item::group(scripts)]
    }

    pub(in crate::app) fn terminal_options(&self) -> Vec<Item> {
        let Some(session) = &self.terminal.session else {
            return vec![];
        };
        let current = session.run.terminal.as_deref();
        let busy = self
            .terminal_sessions()
            .iter()
            .any(|s| Some(s.id.as_str()) == current && s.busy);
        let prefs = &self.settings.prefs.appearance;
        let size = prefs.terminal_size();
        let step = |id: &str, label: &str, by: f32| {
            let next = prefs.terminal_size_after(by);
            Item {
                id: id.into(),
                label: self.local(label).replace("{size}", &format!("{next:.1}")),
                disabled: next == size,
                ..Default::default()
            }
        };
        let mut sizes = Item::group(vec![
            step(SMALLER, "A- {size} pt", -1.),
            step(LARGER, "A+ {size} pt", 1.),
        ]);
        sizes.label = self.local("Text size");
        sizes.icon = Some("textformat.size");
        let mut items = vec![
            Item {
                id: LINE.into(),
                label: self.local(session.run.buffer.status.label(busy)),
                disabled: true,
                ..Default::default()
            },
            sizes,
        ];
        items.extend(self.terminal_items_of(current));
        let folder = self.thread_detail().and_then(|d| d.facts.root.as_deref());
        let folder = folder.map(basename).filter(|folder| !folder.is_empty());
        let detail = match folder {
            Some(folder) => self
                .local("Start another shell in {folder}")
                .replace("{folder}", folder),
            None => self.local("Start another shell in this workspace"),
        };
        let operate = self.terminal_reach().is_some_and(|reach| reach.operate);
        items.push(self.new_terminal_item(detail, operate));
        items
    }

    /// An id that no session of the thread uses, on this client or another.
    fn next_terminal(&self) -> String {
        let known = matches!(self.terminal_list(), Some(Ok(_)))
            && self.terminal_reach().is_some_and(|reach| reach.read);
        let unique = if known { None } else { session::uuid() };
        let current = self.terminal.session.as_ref();
        let current = current.and_then(|session| session.run.terminal.as_deref());
        let taken = self.terminal_sessions().iter().map(|s| s.id.as_str());
        session::next_id(taken.chain(current), unique.as_deref())
    }

    fn run_script(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let scripts = self.thread_scripts();
        let Some(script) = scripts.iter().find(|script| script.id == id) else {
            return;
        };
        let (Some(place), Some(root)) = (
            self.terminal_place(),
            self.thread_detail().and_then(|d| d.facts.root.clone()),
        ) else {
            return;
        };
        let known = matches!(self.terminal_list(), Some(Ok(_)));
        let idle = !self.terminal_sessions().iter().any(|s| s.status.live());
        let terminal = if known && idle {
            "term-1".to_owned()
        } else {
            self.next_terminal()
        };
        let mut env = json!({ "T3CODE_PROJECT_ROOT": root });
        if let Some(worktree) = &place.worktree {
            env["T3CODE_WORKTREE_PATH"] = json!(worktree);
        }
        let launch = Launch {
            place,
            env,
            input: script.input(),
            stop_on_settle: script.stop_on_settle,
        };
        self.open_terminal(Some(terminal), Some(launch), window, cx);
    }

    pub(in crate::app) fn choose_terminal(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(terminal) = id.strip_prefix(SESSION) {
            return self.open_terminal(Some(terminal.to_owned()), None, window, cx);
        }
        if let Some(script) = id.strip_prefix(SCRIPT) {
            return self.run_script(script, window, cx);
        }
        match id {
            NEW => {
                let terminal = self.next_terminal();
                self.open_terminal(Some(terminal), None, window, cx);
            }
            SMALLER | LARGER => self.appearance_change(cx, |prefs| {
                let steps = if id == SMALLER { -1. } else { 1. };
                prefs.set_terminal_size(prefs.terminal_size_after(steps));
            }),
            _ => {}
        }
    }
}
