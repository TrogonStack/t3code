use crate::details::VcsStatus;
use crate::diff;
use crate::keybindings::Keybindings;
use crate::permissions::PermissionState;
use crate::projects::{EnvironmentProjects, MachineKind, ProjectEntry, ThreadTitles};
use crate::providers::Catalog;
use crate::settings_access::AccessMutationResult;
use crate::settings_links::LinkCallEvent;
use crate::settings_projects::Script;
use crate::slow_requests::SlowRequest;
use crate::strip::Branch;
use crate::terminal;
use crate::thread::{Entry, ThreadDetails};
use crate::thread_card::PrLine;
use crate::wire::generated::{ThreadsEntry2LastErrorClass, ThreadsEntry2Status};
use std::collections::HashMap;
use std::fmt;

/// What the window shows about the managed server and its socket.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    NotConnected,
    Starting,
    Connecting,
    /// This environment's session permissions for the live connection. Unknown
    /// while connecting, after a reconnect, or when the session cannot answer.
    Permissions {
        environment_id: String,
        generation: u64,
        state: PermissionState,
    },
    /// Socket is up. `shell` stays `None` until the first shell snapshot lands.
    Connected {
        label: String,
        machine: MachineKind,
        /// The server keeps project pins, so the window offers them.
        can_pin: bool,
        /// The server's own id for the environment, which client-side overrides are keyed by.
        environment_id: String,
        shell: Option<ShellView>,
    },
    Failed(String),
    /// Another saved environment's projects; says nothing about the primary connection.
    Environment(EnvironmentProjects),
    EnvironmentProjectSettings {
        environment: String,
        config: Box<crate::settings_source_control::SourceControlConfig>,
    },
    EnvironmentThemes {
        environment: String,
        themes: Vec<crate::settings_themes::ThemeDefinition>,
    },
    EnvironmentTools {
        environment: String,
        config: Box<crate::settings_tools::EnvironmentToolsConfig>,
    },
    EnvironmentProviders {
        environment: String,
        catalog: Box<Catalog>,
    },
    ArchiveVisibility {
        environment: String,
        hidden_tags: Option<Vec<String>>,
        live_threads: std::sync::Arc<[crate::settings_archive::Thread]>,
    },
    ArchiveChanged {
        environment: Option<String>,
        change: crate::settings_archive::Change,
    },
    /// The primary connection's provider instances, for the composer's model picker.
    Providers(Box<Catalog>),
    /// The primary connection's resolved keybindings, and what the server found wrong in them.
    Keybindings(Box<Keybindings>),
    /// The selected thread's transcript, or why it could not be loaded.
    Thread {
        /// The subscription this transcript belongs to. 0 is the main window.
        key: u64,
        id: String,
        transcript: Result<Vec<Entry>, String>,
    },
    /// A secondary attached thread shown in a side panel.
    ThreadWatch {
        id: String,
        transcript: Result<Vec<Entry>, String>,
    },
    /// The open thread's details-card task list and context usage, from the same subscription.
    ThreadDetails {
        /// The subscription this detail belongs to. 0 is the main window.
        key: u64,
        id: String,
        details: ThreadDetails,
    },
    /// A linked environment's thread subscription, read through its own connection.
    /// Key 0 is the linked view's `SelectThread`; other keys are secondary windows.
    EnvironmentThread {
        key: u64,
        environment: String,
        thread_id: String,
        transcript: Result<Vec<Entry>, String>,
    },
    /// A linked environment's thread details, from the same owning subscription.
    EnvironmentThreadDetails {
        environment: String,
        thread_id: String,
        details: ThreadDetails,
    },
    /// The branch checked out in a workspace root; `None` when it is not a repository.
    Branch {
        root: String,
        branch: Option<Branch>,
    },
    /// A linked environment's branch for a workspace root.
    EnvironmentBranch {
        environment: String,
        root: String,
        branch: Option<Branch>,
    },
    /// The version control status of a directory the details card watches; `None` when the
    /// subscription failed or ended.
    Vcs {
        cwd: String,
        status: Option<VcsStatus>,
    },
    /// A linked environment's version control status for a directory it owns.
    EnvironmentVcs {
        environment: String,
        cwd: String,
        status: Option<VcsStatus>,
    },
    /// One element of a terminal's attach stream, for the thread and terminal it belongs to.
    Terminal {
        thread_id: String,
        terminal_id: String,
        event: terminal::Event,
    },
    /// One element of a linked environment's terminal attach stream. The environment is part of
    /// the identity because two environments can list threads and terminals with the same ids.
    EnvironmentTerminal {
        environment: String,
        thread_id: String,
        terminal_id: String,
        event: terminal::Event,
    },
    /// Running terminal counts from this environment's `subscribeTerminalMetadata` stream.
    TerminalMetadata {
        environment: String,
        running_by_thread: std::collections::BTreeMap<String, usize>,
    },
    Preview {
        environment: String,
        update: Box<crate::preview::Update>,
    },
    /// The working-tree diff of a directory, or why it could not be loaded.
    Diff {
        cwd: String,
        diff: Result<diff::Preview, String>,
    },
    /// The primary connection's unary requests that have waited past their threshold, in the
    /// order they turned slow; empty when none has, and when the socket is gone.
    SlowRequests {
        label: String,
        requests: Vec<SlowRequest>,
    },
    /// The server created the project; the shell lists it once its delta lands.
    ProjectAdded(String),
    /// Why adding a project failed.
    ProjectFailed(String),
    /// The outcome of a request the details card made, by the token it was sent with.
    Call {
        token: u64,
        event: CallEvent,
    },
    /// The outcome of one scoped sharing/access HTTP mutation.
    AccessMutation {
        token: u64,
        result: Result<AccessMutationResult, String>,
    },
    /// The outcome of one scoped peer-link RPC or pairing-code mint.
    PeerLinkCall {
        token: u64,
        event: LinkCallEvent,
    },
}

/// One answer to a card call: streams report `Progress` before they finish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallEvent {
    Progress(serde_json::Value),
    Done(serde_json::Value),
    Failed(String),
}

/// Where the web sidebar lists a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Pinned,
    Active,
    Working,
    Snoozed,
    Settled,
}

/// What the window needs from the shell state, `rows` in sidebar order: sections in
/// `Section` order, each sorted as the web sorts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellView {
    pub projects: usize,
    pub threads: usize,
    /// The native notification selector's activity for every listed thread.
    pub notification_activities: Vec<crate::thread_notifications::ThreadNotificationActivity>,
    /// The quiet title index, shared across shell views until a thread is added, renamed or removed.
    pub thread_titles: ThreadTitles,
    /// Unarchived projects in picker order, scratch included.
    pub project_entries: Vec<ProjectEntry>,
    /// Projects whose every member is archived.
    pub archived_entries: Vec<ProjectEntry>,
    /// Active threads with the fields the archived-thread visibility filter reads.
    pub archive_threads: std::sync::Arc<[crate::settings_archive::Thread]>,
    pub rows: Vec<ThreadRow>,
    /// Each project's own `scripts`, keyed by project id. Settings overrides are applied later.
    pub project_scripts: HashMap<String, Vec<Script>>,
    /// Parent, child and side-chat threads from the same shell snapshot, by thread id.
    pub relationships: HashMap<String, Vec<RelatedThread>>,
    /// Side-thread semantics by thread id, from the shell's lineage and creation source.
    pub side_threads: HashMap<String, crate::side_thread::Kind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationshipKind {
    Parent,
    Fork,
    Subagent,
    SideChat,
}

impl RelationshipKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Parent => "Parent",
            Self::Fork => "Fork",
            Self::Subagent => "Subagent",
            Self::SideChat => "Side chat",
        }
    }
}

/// One row in the details card's Lineage or Side chats section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedThread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub kind: RelationshipKind,
    pub active: bool,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRow {
    /// The environment that owns this thread. Thread ids are only unique within it.
    pub environment: String,
    pub id: String,
    pub project_id: String,
    pub project: String,
    pub title: String,
    /// The shared goal this thread belongs to, while its machine has Thread groups on.
    pub group: Option<ThreadGroup>,
    pub branch: Option<String>,
    pub worktree: bool,
    pub provider_instance: String,
    pub top: Option<TopStatus>,
    pub pr: Option<PrBadge>,
    pub section: Section,
    /// What the hover card adds: the stored model slug, past instances, pull requests, the error.
    pub model: String,
    pub instance_history: Vec<String>,
    pub pr_lines: Vec<PrLine>,
    pub last_error: Option<LastError>,
    /// The thread's own worktree, where its changes live; `None` works in the project root.
    pub worktree_path: Option<String>,
    /// Whether the thread has ever run, which un-quiets the details card's changes row.
    pub has_run: bool,
    /// `updatedAt`, which the composer's Previous worktree row sorts by; `None` if unparseable.
    pub updated_at_ms: Option<i64>,
    /// `hasUnseenCompletion`: the latest completed run is newer than the server's visit mark.
    pub unread: bool,
    /// Linked issue chips, already reduced to what the row and its tooltip show.
    pub issues: Vec<ThreadIssue>,
    /// The shell's live `runningSubagentCount`.
    pub running_subagents: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadIssue {
    pub key: String,
    pub title: String,
    pub url: String,
}

/// `ThreadGroup` from the shell wire: groups join across machines by id, not by name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ThreadGroup {
    pub id: String,
    pub name: String,
}

/// The card's error row: `usage_limit` is a warning, any other class an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastError {
    UsageLimit,
    Other,
}

/// A pull request's state as the badge tones it; `Pending` has no snapshot yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Pending,
    Open,
    Draft,
    Closed,
    Merged,
}

/// The web's `ThreadPullRequestBadgePresentation`: the number, `+N` for several, or the layer
/// count of a stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrBadge {
    pub state: PrState,
    pub stack: bool,
    pub text: String,
    /// The pull request a click opens, for a badge that is a link.
    pub url: Option<String>,
    /// `opensList`: a stack or several pull requests, so a click shows the list, not a link.
    pub opens_list: bool,
    /// The repository of a link that has no snapshot or list line yet, to open its detail.
    pub repository: Option<String>,
}

/// The status the web's thread card shows at the top right (`topStatus` in `SidebarThreadRow`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopStatus {
    Working,
    Waiting,
    Limited,
    Failed,
}

impl TopStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Waiting => "Waiting",
            Self::Limited => "Limited",
            Self::Failed => "Failed",
        }
    }

    /// `resolveSidebarThreadStatus` without approvals, input and guest requests, which the row
    /// does not carry yet.
    pub fn of(
        status: ThreadsEntry2Status,
        blocked_on_thread_wait: bool,
        last_error_class: Option<ThreadsEntry2LastErrorClass>,
    ) -> Option<Self> {
        use ThreadsEntry2Status as S;
        match status {
            S::Running if blocked_on_thread_wait => Some(Self::Waiting),
            S::Preparing | S::Queued | S::Starting | S::Running | S::Waiting => Some(Self::Working),
            S::Idle => Some(Self::Waiting),
            S::Failed if last_error_class == Some(ThreadsEntry2LastErrorClass::UsageLimit) => {
                Some(Self::Limited)
            }
            S::Failed => Some(Self::Failed),
            _ => None,
        }
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        noun.to_owned()
    } else {
        format!("{noun}s")
    }
}

impl Status {
    pub fn shell_thread_titles(&self) -> Option<&ThreadTitles> {
        match self {
            Self::Connected {
                shell: Some(shell), ..
            } => Some(&shell.thread_titles),
            _ => None,
        }
    }

    /// Whether settings panels fed from the project list (the scheduled task editor, the Projects
    /// tab) need it again: `Connected` arrives first without a shell, and the shell lands later.
    pub fn projects_changed(&self, previous: &Status) -> bool {
        type Lists<'a> = Option<(&'a str, Option<(&'a [ProjectEntry], &'a [ProjectEntry])>)>;
        fn lists(status: &Status) -> Lists<'_> {
            match status {
                Status::Connected {
                    environment_id,
                    shell,
                    ..
                } => Some((
                    environment_id,
                    shell
                        .as_ref()
                        .map(|s| (&s.project_entries[..], &s.archived_entries[..])),
                )),
                _ => None,
            }
        }
        match (lists(self), lists(previous)) {
            (Some(next), Some(old)) => next != old,
            (Some(_), None) => true,
            _ => false,
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConnected => f.write_str("Not connected"),
            Self::Starting => f.write_str("Starting server..."),
            Self::Connecting => f.write_str("Connecting..."),
            Self::Permissions { .. } => f.write_str("Permissions"),
            Self::Connected {
                label, shell: None, ..
            } => write!(f, "Connected to {label}"),
            Self::Connected {
                label,
                shell: Some(ShellView {
                    projects, threads, ..
                }),
                ..
            } => write!(
                f,
                "Connected to {label} \u{b7} {projects} {} \u{b7} {threads} {}",
                plural(*projects, "project"),
                plural(*threads, "thread"),
            ),
            Self::Failed(message) => f.write_str(message),
            Self::Environment(other) => write!(f, "Environment {}", other.label),
            Self::EnvironmentProjectSettings { .. } => f.write_str("Environment project settings"),
            Self::EnvironmentThemes { .. } => f.write_str("Environment themes"),
            Self::EnvironmentTools { .. } => f.write_str("Environment Tools settings"),
            Self::EnvironmentProviders { .. } => f.write_str("Environment provider settings"),
            Self::ArchiveVisibility { .. } => f.write_str("Archive visibility"),
            Self::ArchiveChanged { .. } => f.write_str("Archive changed"),
            Self::Providers(_) => f.write_str("Providers"),
            Self::Thread { id, .. } => write!(f, "Thread {id}"),
            Self::ThreadWatch { id, .. } => write!(f, "Watched thread {id}"),
            Self::ThreadDetails { id, .. } => write!(f, "Details of thread {id}"),
            Self::EnvironmentThread {
                environment,
                thread_id,
                ..
            } => write!(f, "Thread {thread_id} on {environment}"),
            Self::EnvironmentThreadDetails {
                environment,
                thread_id,
                ..
            } => write!(f, "Details of thread {thread_id} on {environment}"),
            Self::Branch { root, .. } => write!(f, "Branch of {root}"),
            Self::EnvironmentBranch {
                environment, root, ..
            } => {
                write!(f, "Branch of {root} on {environment}")
            }
            Self::Vcs { cwd, .. } => write!(f, "Status of {cwd}"),
            Self::EnvironmentVcs {
                environment, cwd, ..
            } => {
                write!(f, "Status of {cwd} on {environment}")
            }
            Self::Terminal {
                thread_id,
                terminal_id,
                ..
            } => write!(f, "Terminal {terminal_id} of {thread_id}"),
            Self::EnvironmentTerminal {
                environment,
                thread_id,
                terminal_id,
                ..
            } => write!(f, "Terminal {terminal_id} of {thread_id} on {environment}"),
            Self::TerminalMetadata { .. } => f.write_str("Terminal metadata"),
            Self::Preview { .. } => f.write_str("Preview"),
            Self::Diff { cwd, .. } => write!(f, "Diff of {cwd}"),
            Self::Call { token, .. } => write!(f, "Call {token}"),
            Self::AccessMutation { token, .. } => write!(f, "AccessMutation {token}"),
            Self::PeerLinkCall { token, .. } => write!(f, "PeerLinkCall {token}"),
            Self::ProjectAdded(id) => write!(f, "ProjectAdded {id}"),
            Self::ProjectFailed(message) => write!(f, "ProjectFailed {message}"),
            Self::SlowRequests { requests, .. } => write!(f, "SlowRequests {}", requests.len()),
            Self::Keybindings(keybindings) => {
                write!(f, "Keybindings {}", keybindings.rules.len())
            }
        }
    }
}

pub type StatusSender = async_channel::Sender<Status>;

pub fn publish(sender: &StatusSender, status: Status) {
    // Unbounded, so this only fails once the window is gone.
    let _ = sender.try_send(status);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_top_status_follows_the_web() {
        let of = |status, blocked, class| TopStatus::of(status, blocked, class);
        assert_eq!(
            of(ThreadsEntry2Status::Running, false, None),
            Some(TopStatus::Working)
        );
        assert_eq!(
            of(ThreadsEntry2Status::Running, true, None),
            Some(TopStatus::Waiting)
        );
        assert_eq!(
            of(ThreadsEntry2Status::Idle, false, None),
            Some(TopStatus::Waiting)
        );
        assert_eq!(
            of(
                ThreadsEntry2Status::Failed,
                false,
                Some(ThreadsEntry2LastErrorClass::UsageLimit)
            ),
            Some(TopStatus::Limited)
        );
        assert_eq!(
            of(ThreadsEntry2Status::Failed, false, None),
            Some(TopStatus::Failed)
        );
        assert_eq!(of(ThreadsEntry2Status::Completed, false, None), None);
    }

    #[test]
    fn connected_text_includes_counts_once_known() {
        let label = "Local".to_owned();
        let waiting = Status::Connected {
            label: label.clone(),
            machine: MachineKind::Server,
            can_pin: false,
            environment_id: String::new(),
            shell: None,
        };
        assert_eq!(waiting.to_string(), "Connected to Local");
        let known = Status::Connected {
            label: label.clone(),
            machine: MachineKind::Server,
            can_pin: false,
            environment_id: String::new(),
            shell: Some(ShellView {
                projects: 2,
                threads: 14,
                ..Default::default()
            }),
        };
        assert_eq!(
            known.to_string(),
            "Connected to Local \u{b7} 2 projects \u{b7} 14 threads"
        );
        let single = Status::Connected {
            label,
            machine: MachineKind::Server,
            can_pin: false,
            environment_id: String::new(),
            shell: Some(ShellView {
                projects: 1,
                threads: 1,
                ..Default::default()
            }),
        };
        assert_eq!(
            single.to_string(),
            "Connected to Local \u{b7} 1 project \u{b7} 1 thread"
        );
    }

    #[test]
    fn a_seeded_shell_changes_the_project_lists() {
        let connected = |entries: Vec<ProjectEntry>| Status::Connected {
            label: "Local".to_owned(),
            machine: MachineKind::Server,
            can_pin: false,
            environment_id: "primary".to_owned(),
            shell: Some(ShellView {
                project_entries: entries,
                ..Default::default()
            }),
        };
        let waiting = Status::Connected {
            label: "Local".to_owned(),
            machine: MachineKind::Server,
            can_pin: false,
            environment_id: "primary".to_owned(),
            shell: None,
        };
        let named = |id: &str| ProjectEntry {
            key: id.to_owned(),
            id: id.to_owned(),
            member_ids: vec![id.to_owned()],
            title: id.to_owned(),
            icon: crate::projects::ProjectIcon::for_title(""),
            pinned: false,
            scratch: false,
            root: String::new(),
            logical_key: None,
            remote: Vec::new(),
            repository: None,
            members: Vec::new(),
            archived: false,
        };
        let entry = named("a");
        let seeded = connected(vec![entry.clone()]);
        assert!(seeded.projects_changed(&waiting));
        assert!(!seeded.projects_changed(&connected(vec![entry.clone()])));
        assert!(connected(vec![entry, named("b")]).projects_changed(&seeded));
        assert!(!Status::Connecting.projects_changed(&seeded));
    }
}
