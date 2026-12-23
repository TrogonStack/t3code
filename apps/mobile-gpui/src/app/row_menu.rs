//! What holding a thread in the list offers.
use super::popup::Item;
use super::thread_panels::RowSheet;
use super::*;

/// A menu that would hold one item is that item.
fn submenu(id: &str, label: String, icon: &'static str, mut items: Vec<Item>) -> Option<Item> {
    match items.len() {
        0 => None,
        1 => items.pop(),
        _ => Some(Item {
            icon: Some(icon),
            ..Item::menu(id, label, items)
        }),
    }
}

impl App {
    pub(super) fn row_items(&self, owner: Owner, id: &str) -> Vec<Item> {
        let Some((env, row)) = self
            .environments
            .iter()
            .find(|env| env.id == owner && env.status == Status::Connected)
            .and_then(|env| Some((env, env.rows.iter().find(|row| row.id == id)?)))
        else {
            return vec![];
        };
        let Some(info) = env.info.as_ref() else {
            return vec![];
        };
        let features = &info.features;
        let item = |id: &str, label: &str, icon, disabled| Item {
            id: id.into(),
            label: self.local(label),
            icon: Some(icon),
            disabled,
            ..Default::default()
        };
        let scratch = env
            .projects
            .iter()
            .any(|project| project.id == row.project_id && project.scratch);
        let mut organize = vec![];
        if env.access.operate
            && features.moves_workspace
            && !row.side_chat
            && !row.subagent
            && row.stays
        {
            organize.push(item("move", "Move to project…", "folder", !row.at_rest));
        }
        if features.turns_into_project && row.worktree.is_some() && !row.side_chat && scratch {
            organize.push(item(
                "into-project",
                "Turn into project",
                "folder.badge.plus",
                !row.at_rest,
            ));
        }
        let mut leave = vec![];
        if env.access.operate && features.links && row.stays {
            leave.push(item(
                "handoff",
                "Continue on another machine",
                "arrow.up.right",
                !row.at_rest,
            ));
        }
        if env.access.access_write && features.shares_with_guests {
            leave.push(item(
                "guest",
                "Share with guest",
                "person.badge.plus",
                false,
            ));
        }
        submenu("organize", self.local("Organize"), "folder", organize)
            .into_iter()
            .chain(submenu(
                "hand-off",
                self.local("Hand off"),
                "arrow.up.right",
                leave,
            ))
            .collect()
    }

    pub(super) fn choose_row(
        &mut self,
        owner: Owner,
        thread: String,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_swipes(cx);
        let sheet = match id {
            "move" => RowSheet::Project,
            "handoff" => RowSheet::Handoff,
            "guest" => RowSheet::Guest,
            "into-project" if self.operates(owner) => {
                return self.turn_into_project(owner, thread, cx);
            }
            "into-project" => {
                return self.alert_text(
                    &self.local("Could not turn thread into a project"),
                    &self.local("This connection cannot change threads."),
                    window,
                    cx,
                );
            }
            _ => return,
        };
        self.open_row_sheet((owner, thread), sheet, window, cx);
    }

    fn operates(&self, owner: Owner) -> bool {
        self.environments
            .iter()
            .any(|env| env.id == owner && env.access.operate)
    }
}
