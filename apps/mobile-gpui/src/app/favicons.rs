use super::{Access, App, Command, Environment, Status, ThreadRow};
use crate::net::favicons::{Reply, Request};
use gpui::Image;
use std::{
    cell::RefCell,
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

const MAX_ENTRIES: usize = 128;
const MAX_LOADING: usize = 6;
const REFRESH: Duration = Duration::from_secs(30 * 60);

struct Entry {
    request: Request,
    loaded: Option<Instant>,
    image: Option<Arc<Image>>,
}

#[derive(Default)]
pub(super) struct Cache(RefCell<VecDeque<Entry>>);

impl Cache {
    pub(super) fn entry_count(&self) -> usize {
        self.0.borrow().len()
    }

    pub(super) fn receive(&mut self, access: Access, reply: Reply) {
        if access.read
            && reply.request.epoch == access.epoch
            && let Some(entry) = self
                .0
                .get_mut()
                .iter_mut()
                .find(|e| e.request == reply.request)
        {
            entry.image = reply.image.map(Arc::new);
            entry.loaded = Some(Instant::now());
        }
    }
}

impl App {
    pub(super) fn project_icon(&self, env: &Environment, thread: &ThreadRow) -> Option<Arc<Image>> {
        if env.status != Status::Connected || !env.access.read {
            return None;
        }
        let project = env.projects.iter().find(|p| p.id == thread.project_id)?;
        if project.root.trim().is_empty() {
            return None;
        }
        let mut entries = env.icons.0.borrow_mut();
        let index = entries.iter().position(|e| {
            e.request.epoch == env.access.epoch
                && e.request.root == project.root
                && e.request.path == project.favicon_path
        });
        if let Some(index) = index {
            if index > 0 {
                let current = entries.remove(index)?;
                entries.push_front(current);
            }
            let entry = &entries[0];
            if entry.loaded.is_none_or(|time| time.elapsed() < REFRESH) {
                return entry.image.clone();
            }
        }
        // Completing a visible row's request repaints the list and admits the next one.
        if entries.iter().filter(|e| e.loaded.is_none()).count() >= MAX_LOADING {
            return index.and_then(|_| entries[0].image.clone());
        }
        let request = Request {
            epoch: env.access.epoch,
            root: project.root.clone(),
            path: project.favicon_path.clone(),
        };
        self.commands
            .try_send((env.id, Command::Favicon(request.clone())))
            .ok()?;
        if index.is_some() {
            entries[0].loaded = None;
            return entries[0].image.clone();
        }
        if entries.len() >= MAX_ENTRIES
            && let Some(oldest) = entries.iter().rposition(|e| e.loaded.is_some())
        {
            entries.remove(oldest);
        }
        entries.push_front(Entry {
            request,
            loaded: None,
            image: None,
        });
        None
    }
}
